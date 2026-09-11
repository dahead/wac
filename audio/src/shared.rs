use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::eq;
use crate::viz;

pub(crate) const RELAXED: Ordering = Ordering::Relaxed;

/// Lock-free SPSC ring of `f32` samples bridging the decoder/controller thread
/// (sole producer) and the realtime output callback (sole consumer). The old
/// `Mutex<VecDeque>` here meant the realtime callback could block on the
/// controller mid-`extend` (priority inversion → dropouts) — the same hazard
/// [`viz::VizRing`] documents for the visualizer tap.
///
/// Cells are `f32` bits in `AtomicU32` (Relaxed), `head`/`tail` are monotonic
/// counters masked into a power-of-two buffer. The consumer advances `head`
/// with a CAS; the producer's [`PcmRing::clear`] jumps `head` to `tail`, which
/// makes a racing consumer CAS fail so it discards what it copied (one callback
/// of silence on a hard cut — exactly what stop/seek want).
pub(crate) struct PcmRing {
    buf: Box<[AtomicU32]>,
    mask: usize,
    /// Read position (monotonic). Advanced by the consumer via CAS; jumped
    /// forward to `tail` by the producer on clear.
    head: AtomicUsize,
    /// Write position (monotonic). Only the producer advances it.
    tail: AtomicUsize,
}

impl PcmRing {
    pub(crate) fn new(capacity: usize) -> Self {
        let cap = capacity.max(2).next_power_of_two();
        Self {
            buf: (0..cap).map(|_| AtomicU32::new(0)).collect(),
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// Samples currently buffered. Callable from any thread.
    pub(crate) fn len(&self) -> usize {
        let t = self.tail.load(Ordering::Acquire);
        let h = self.head.load(Ordering::Acquire);
        t.wrapping_sub(h)
    }

    /// Producer: append samples, returning how many fit (overflow is dropped).
    pub(crate) fn push(&self, src: &[f32]) -> usize {
        let t = self.tail.load(Ordering::Relaxed);
        let h = self.head.load(Ordering::Acquire);
        let space = self.buf.len() - t.wrapping_sub(h);
        let n = src.len().min(space);
        for (i, &s) in src[..n].iter().enumerate() {
            self.buf[t.wrapping_add(i) & self.mask].store(s.to_bits(), Ordering::Relaxed);
        }
        self.tail.store(t.wrapping_add(n), Ordering::Release);
        n
    }

    /// Consumer: copy up to `dst.len()` samples into `dst`, returning the count.
    /// Returns 0 when a concurrent [`PcmRing::clear`] invalidated the read (the
    /// copied data may be stale, so the caller must not use it).
    pub(crate) fn pop(&self, dst: &mut [f32]) -> usize {
        let h = self.head.load(Ordering::Relaxed);
        let t = self.tail.load(Ordering::Acquire);
        let avail = t.wrapping_sub(h);
        let n = dst.len().min(avail);
        if n == 0 {
            return 0;
        }
        for (i, d) in dst[..n].iter_mut().enumerate() {
            *d = f32::from_bits(self.buf[h.wrapping_add(i) & self.mask].load(Ordering::Relaxed));
        }
        match self
            .head
            .compare_exchange(h, h.wrapping_add(n), Ordering::AcqRel, Ordering::Relaxed)
        {
            Ok(_) => n,
            Err(_) => 0,
        }
    }

    /// Producer: discard everything buffered (a hard cut).
    pub(crate) fn clear(&self) {
        self.head
            .store(self.tail.load(Ordering::Relaxed), Ordering::Release);
    }
}

/// Commands from the UI thread to the decoder thread.
pub(crate) enum Command {
    Load(PathBuf),
    Play,
    Pause,
    Stop,
    Seek(f64),
    /// Queue the next track for gapless playback (`None` clears the queue).
    Enqueue(Option<PathBuf>),
    DspEnable(usize, bool),
    DspSwap(usize, usize),
    DspParam(usize, usize, f32),
}

/// State shared between the UI thread, decoder thread, and output callback.
pub(crate) struct Shared {
    /// Whether audio is actively flowing — gates the output-callback drain and
    /// the controller's production. Stays true through a fade-out so the buffered
    /// tail rings down; the controller clears it once the master gain hits zero.
    pub(crate) active: AtomicBool,
    /// The user's transport intent, driving `is_playing()` / the UI. Set
    /// immediately on play/pause/stop so the UI never lags the audio fade
    /// (mirrors how Winamp's output plugin decouples fade from transport state).
    pub(crate) intent: AtomicBool,
    /// Set when the current track has been fully *decoded* (EOF). The track is
    /// only truly *finished* once this is set and the output buffer is drained.
    pub(crate) decode_done: AtomicBool,
    /// Output gain in `[0, 1]`, stored as `f32` bits.
    pub(crate) volume_bits: AtomicU32,
    /// Stereo balance in `[-1, 1]` (0 = centered), stored as `f32` bits.
    pub(crate) balance_bits: AtomicU32,
    /// ReplayGain mode: 0 = off, 1 = track gain, 2 = album gain. Applied per-feed
    /// by the controller (so a crossfade normalizes each track independently).
    pub(crate) replaygain_mode: AtomicU32,
    /// ReplayGain preamp in dB (`f32` bits), added to the selected gain.
    pub(crate) replaygain_preamp_bits: AtomicU32,
    /// Output-stage master gain in `[0, 1]` (`f32` bits), applied per-frame by
    /// the output callback on top of volume/balance for whole-output fades
    /// (play/stop/pause). The callback ramps it toward `master_target_bits` by
    /// `master_step_bits` per frame; `1.0` = full, `0.0` = silent.
    pub(crate) master_gain_bits: AtomicU32,
    /// Target the master gain ramps toward (`f32` bits).
    pub(crate) master_target_bits: AtomicU32,
    /// Per-frame master-gain ramp step (`f32` bits); `>= 1.0` = instant.
    pub(crate) master_step_bits: AtomicU32,
    /// Target output buffer depth in frames (per-channel). The controller keeps
    /// the ring buffer topped up to this; lower = lower latency (shorter
    /// crossfade/skip pre-roll), higher = more underrun-resistant. Set from the
    /// `output_buffer_ms` config.
    pub(crate) buffer_frames: AtomicU32,
    /// Crossfade length in output frames (0 = disabled ⇒ gapless). Set from the
    /// `crossfade_secs` config; read by the controller.
    pub(crate) crossfade_frames: AtomicU32,
    /// Crossfade length in output frames for *manual* track changes
    /// (Next/Prev/double-click), independent of `crossfade_frames`. 0 (default)
    /// = manual changes hard-cut + fade in; automatic end-of-track advances use
    /// `crossfade_frames`. (Winamp exposed the two lengths separately.)
    pub(crate) crossfade_manual_frames: AtomicU32,
    /// Whole-output fade lengths in output frames (0 = instant). Set from config,
    /// read by the controller to drive the master-gain ramp.
    pub(crate) fade_in_frames: AtomicU32,
    pub(crate) fade_out_stop_frames: AtomicU32,
    pub(crate) fade_out_pause_frames: AtomicU32,
    /// Frames emitted by the output callback (for the play position).
    pub(crate) played_frames: AtomicU64,
    /// Output callbacks the ring could not fill while audio was flowing — real
    /// dropouts. Bumped by the realtime callback, which does atomics only; the
    /// controller thread polls these and does the (rate-limited) logging.
    pub(crate) underruns: AtomicU64,
    /// Frames of silence emitted because the ring was starved.
    pub(crate) underrun_frames: AtomicU64,
    /// Late-callback instrument. The underrun counters cannot see a callback
    /// that runs late — a callback that is not running reports nothing at all —
    /// so the output stage times itself: every callback records how long it had
    /// been since the previous one, against the audio that one delivered. All
    /// bumped by the realtime callback with atomics only; the controller thread
    /// polls them and does the logging.
    ///
    /// Output callbacks since launch, the denominator for `late_callbacks`.
    pub(crate) callbacks: AtomicU64,
    /// Callbacks that arrived a whole period or more after their predecessor
    /// (see `LATE_FACTOR`) — a wakeup missed outright, not jitter.
    pub(crate) late_callbacks: AtomicU64,
    /// Worst gap between two consecutive callbacks, in microseconds.
    pub(crate) callback_gap_peak_us: AtomicU64,
    /// Worst time spent *inside* one callback, in microseconds. Separates the
    /// two ways a gap grows: our own fill being slow, or the thread not being
    /// scheduled. Only the second is what thread priority would fix.
    pub(crate) callback_work_peak_us: AtomicU64,
    /// The last callback's period (its frame count at the output rate), in
    /// microseconds — the scale the two peaks above are read against.
    pub(crate) callback_period_us: AtomicU64,
    /// Smallest lead seen, in microseconds: how much audio the device still had
    /// queued when the callback was entered — the time left before it would
    /// have run dry. This is the deadline itself rather than a proxy for it, so
    /// it is the number that says whether a late callback ever cost anything.
    /// `u64::MAX` = never measured (the device reports no delay).
    pub(crate) callback_lead_min_us: AtomicU64,
    /// Whether the output stage clamps to [-1, 1] before handing samples to the
    /// device. On by default: EQ preamp, per-band gain, ReplayGain preamp and
    /// the DSP chain can all push the signal past full scale, and everything
    /// downstream clips it anyway — worse, and out of our hands. Off = the
    /// samples reach the device exactly as produced.
    pub(crate) clip_guard: AtomicBool,
    /// Whether the output stage adds TPDF dither before quantizing to an
    /// integer sample format. On by default, and inert on a float device (the
    /// usual case here: PipeWire negotiates F32, an ALSA hardware device opened
    /// by name does not). Off = plain rounding, which is quieter by 4.77 dB and
    /// distorts instead of hissing on anything near the LSB.
    pub(crate) dither: AtomicBool,
    /// Frames in which the guard clamped at least one sample. Bumped by the
    /// realtime callback (atomics only); the controller does the logging.
    pub(crate) clipped_frames: AtomicU64,
    /// Largest absolute sample value the guard has seen, as `f32` bits. Says how
    /// far past full scale the signal went, which is what tells the user how
    /// much gain to take back out.
    pub(crate) clip_peak_bits: AtomicU32,
    /// Incremented each time the decoder flows gaplessly into the queued track,
    /// so the UI can sync the playlist's current index.
    pub(crate) advance_count: AtomicU64,
    /// Current track duration in seconds, stored as `f64` bits.
    pub(crate) total_bits: AtomicU64,
    /// Decoded, resampled, interleaved samples awaiting output (lock-free; the
    /// realtime callback drains it without ever blocking on the controller).
    pub(crate) buffer: PcmRing,
    /// Lock-free stereo tap of recently-output samples, for the visualizer.
    pub(crate) viz: viz::VizRing,
    pub(crate) out_rate: u32,
    pub(crate) out_channels: usize,

    // --- EQ settings (read by the decoder thread when `eq_dirty` is set) ---
    pub(crate) eq_enabled: AtomicBool,
    pub(crate) eq_preamp_bits: AtomicU32,
    pub(crate) eq_gains: [AtomicU32; eq::BANDS],
    pub(crate) eq_dirty: AtomicBool,

    /// Published plugin chain: `(name, enabled)` per plugin, in order. Written by
    /// the decoder thread, read by the UI.
    pub(crate) dsp_list: std::sync::Mutex<Vec<(String, bool)>>,
    /// Published plugin parameters, per plugin (parallel to `dsp_list`).
    pub(crate) dsp_params: std::sync::Mutex<Vec<Vec<dsp::Param>>>,

    /// Current track's source sample rate (Hz) and average bitrate (kbps), for
    /// the main-window readout. Set on load.
    pub(crate) track_rate: AtomicU32,
    pub(crate) track_kbps: AtomicU32,
}

impl Shared {
    pub(crate) fn new(out_rate: u32, out_channels: usize) -> Self {
        Self {
            active: AtomicBool::new(false),
            intent: AtomicBool::new(false),
            decode_done: AtomicBool::new(false),
            volume_bits: AtomicU32::new(1.0f32.to_bits()),
            balance_bits: AtomicU32::new(0.0f32.to_bits()),
            replaygain_mode: AtomicU32::new(0),
            replaygain_preamp_bits: AtomicU32::new(0.0f32.to_bits()),
            // Start silent so the first play fades in like any other (Winamp's
            // fade-on-play applies uniformly, including the first track).
            master_gain_bits: AtomicU32::new(0.0f32.to_bits()),
            master_target_bits: AtomicU32::new(0.0f32.to_bits()),
            master_step_bits: AtomicU32::new(1.0f32.to_bits()),
            // Default ~0.5 s at the output rate (the historical hardcoded depth).
            buffer_frames: AtomicU32::new(out_rate / 2),
            crossfade_frames: AtomicU32::new(0),
            crossfade_manual_frames: AtomicU32::new(0),
            fade_in_frames: AtomicU32::new(0),
            fade_out_stop_frames: AtomicU32::new(0),
            fade_out_pause_frames: AtomicU32::new(0),
            played_frames: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            underrun_frames: AtomicU64::new(0),
            callbacks: AtomicU64::new(0),
            late_callbacks: AtomicU64::new(0),
            callback_gap_peak_us: AtomicU64::new(0),
            callback_work_peak_us: AtomicU64::new(0),
            callback_period_us: AtomicU64::new(0),
            callback_lead_min_us: AtomicU64::new(u64::MAX),
            clip_guard: AtomicBool::new(true),
            dither: AtomicBool::new(true),
            clipped_frames: AtomicU64::new(0),
            clip_peak_bits: AtomicU32::new(0.0f32.to_bits()),
            advance_count: AtomicU64::new(0),
            total_bits: AtomicU64::new(0),
            // Sized for ~4 s at the output format: comfortably above the largest
            // configurable buffer target (2 s) plus one production block.
            buffer: PcmRing::new(out_rate as usize * out_channels * 4),
            viz: viz::VizRing::new(),
            out_rate,
            out_channels,
            eq_enabled: AtomicBool::new(false),
            eq_preamp_bits: AtomicU32::new(0.0f32.to_bits()),
            eq_gains: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            eq_dirty: AtomicBool::new(true),
            dsp_list: std::sync::Mutex::new(Vec::new()),
            dsp_params: std::sync::Mutex::new(Vec::new()),
            track_rate: AtomicU32::new(0),
            track_kbps: AtomicU32::new(0),
        }
    }

    /// Per-channel gains `(left, right)` from the balance setting. Balance
    /// attenuates the opposite channel (Winamp-style): −1 = only left, +1 = only
    /// right, 0 = both at full.
    pub(crate) fn channel_gains(&self) -> (f32, f32) {
        let b = f32::from_bits(self.balance_bits.load(RELAXED));
        (1.0 - b.max(0.0), 1.0 + b.min(0.0))
    }

    pub(crate) fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(RELAXED))
    }
    /// Output-stage master fade gain (`1.0` = none).
    pub(crate) fn master_gain(&self) -> f32 {
        f32::from_bits(self.master_gain_bits.load(RELAXED))
    }
    pub(crate) fn master_target(&self) -> f32 {
        f32::from_bits(self.master_target_bits.load(RELAXED))
    }
    pub(crate) fn master_step(&self) -> f32 {
        f32::from_bits(self.master_step_bits.load(RELAXED))
    }
    pub(crate) fn set_master_gain(&self, g: f32) {
        self.master_gain_bits
            .store(g.clamp(0.0, 1.0).to_bits(), RELAXED);
    }
    /// Begin (or set) a master-gain ramp toward `target` at `step` per frame.
    /// A `frames` of 0 means instant (step ≥ 1.0).
    pub(crate) fn set_master_ramp(&self, target: f32, frames: u32) {
        let step = if frames == 0 {
            1.0
        } else {
            1.0 / frames as f32
        };
        self.master_target_bits
            .store(target.clamp(0.0, 1.0).to_bits(), RELAXED);
        self.master_step_bits.store(step.to_bits(), RELAXED);
    }

    /// Record a clipping burst from the output callback: `frames` frames in
    /// which at least one sample was clamped, and the largest absolute value
    /// seen. Comparing `f32` bit patterns is a valid ordering here because the
    /// peak is non-negative; a non-finite one is dropped rather than stored.
    pub(crate) fn record_clipping(&self, frames: u64, peak: f32) {
        self.clipped_frames.fetch_add(frames, RELAXED);
        if peak.is_finite() {
            self.clip_peak_bits.fetch_max(peak.to_bits(), RELAXED);
        }
    }
    /// Largest absolute sample value the clip guard has seen (`1.0` = full scale).
    pub(crate) fn clip_peak(&self) -> f32 {
        f32::from_bits(self.clip_peak_bits.load(RELAXED))
    }

    // --- Output stage: the PCM ring buffer lives here (the realtime callback
    // needs lock-free shared access), but it is written/queried only through
    // these methods — conceptually the Output stage owns it. ---

    /// Append produced interleaved samples to the output buffer (drains `src`).
    /// Only the controller thread may call this (single producer).
    pub(crate) fn push_output(&self, src: &mut Vec<f32>) {
        let n = self.buffer.push(src);
        if n < src.len() {
            // The controller paces production against `buffer_frames`, so this
            // only fires if the target somehow exceeds the ring capacity.
            tracing::warn!(
                dropped = src.len() - n,
                "output ring full; dropping samples"
            );
        }
        src.clear();
    }
    /// Number of interleaved samples currently buffered for output.
    pub(crate) fn output_buffered(&self) -> usize {
        self.buffer.len()
    }
    /// Discard all buffered output (a hard cut: Stop/Seek/hard Load). Only the
    /// controller thread may call this (it acts as the producer side).
    pub(crate) fn clear_output(&self) {
        self.buffer.clear();
    }
    pub(crate) fn total_secs(&self) -> f64 {
        f64::from_bits(self.total_bits.load(RELAXED))
    }
    pub(crate) fn set_total_secs(&self, s: f64) {
        self.total_bits.store(s.to_bits(), RELAXED);
    }
}

#[cfg(test)]
mod tests {
    use super::PcmRing;

    #[test]
    fn ring_roundtrips_in_order() {
        let r = PcmRing::new(16);
        let src: Vec<f32> = (0..10).map(|i| i as f32).collect();
        assert_eq!(r.push(&src), 10);
        assert_eq!(r.len(), 10);
        let mut dst = [0.0f32; 6];
        assert_eq!(r.pop(&mut dst), 6);
        assert_eq!(dst, [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        let mut rest = [0.0f32; 8];
        assert_eq!(r.pop(&mut rest), 4);
        assert_eq!(&rest[..4], &[6.0, 7.0, 8.0, 9.0]);
        assert_eq!(r.len(), 0);
    }

    #[test]
    fn ring_wraps_across_the_capacity_boundary() {
        let r = PcmRing::new(8);
        let mut dst = [0.0f32; 8];
        // Repeated push/pop cycles force head/tail past the wrap point.
        for round in 0..10 {
            let src: Vec<f32> = (0..5).map(|i| (round * 5 + i) as f32).collect();
            assert_eq!(r.push(&src), 5);
            assert_eq!(r.pop(&mut dst[..5]), 5);
            assert_eq!(&dst[..5], &src[..]);
        }
    }

    #[test]
    fn ring_drops_overflow_instead_of_overwriting() {
        let r = PcmRing::new(4); // rounds to capacity 4
        assert_eq!(r.push(&[1.0, 2.0, 3.0]), 3);
        assert_eq!(r.push(&[4.0, 5.0]), 1); // only one slot left
        let mut dst = [0.0f32; 4];
        assert_eq!(r.pop(&mut dst), 4);
        assert_eq!(dst, [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn clear_empties_the_ring() {
        let r = PcmRing::new(8);
        r.push(&[1.0, 2.0, 3.0]);
        r.clear();
        assert_eq!(r.len(), 0);
        let mut dst = [0.0f32; 4];
        assert_eq!(r.pop(&mut dst), 0);
        // The ring keeps working after a clear.
        r.push(&[7.0]);
        assert_eq!(r.pop(&mut dst[..1]), 1);
        assert_eq!(dst[0], 7.0);
    }
}
