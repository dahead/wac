use std::path::PathBuf;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::eq;
use crate::viz;

pub(crate) const RELAXED: Ordering = Ordering::Relaxed;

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
    /// Incremented each time the decoder flows gaplessly into the queued track,
    /// so the UI can sync the playlist's current index.
    pub(crate) advance_count: AtomicU64,
    /// Current track duration in seconds, stored as `f64` bits.
    pub(crate) total_bits: AtomicU64,
    /// Decoded, resampled, interleaved samples awaiting output.
    pub(crate) buffer: std::sync::Mutex<VecDeque<f32>>,
    /// Mono tap of recently-output samples, for the visualizer.
    pub(crate) viz: std::sync::Mutex<viz::VizRing>,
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
            advance_count: AtomicU64::new(0),
            total_bits: AtomicU64::new(0),
            buffer: std::sync::Mutex::new(VecDeque::new()),
            viz: std::sync::Mutex::new(viz::VizRing::new()),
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
        self.master_gain_bits.store(g.clamp(0.0, 1.0).to_bits(), RELAXED);
    }
    /// Begin (or set) a master-gain ramp toward `target` at `step` per frame.
    /// A `frames` of 0 means instant (step ≥ 1.0).
    pub(crate) fn set_master_ramp(&self, target: f32, frames: u32) {
        let step = if frames == 0 { 1.0 } else { 1.0 / frames as f32 };
        self.master_target_bits.store(target.clamp(0.0, 1.0).to_bits(), RELAXED);
        self.master_step_bits.store(step.to_bits(), RELAXED);
    }

    // --- Output stage: the PCM ring buffer lives here (the realtime callback
    // needs lock-free shared access), but it is written/queried only through
    // these methods — conceptually the Output stage owns it. ---

    /// Append produced interleaved samples to the output buffer (drains `src`).
    pub(crate) fn push_output(&self, src: &mut Vec<f32>) {
        self.buffer.lock().unwrap().extend(src.drain(..));
    }
    /// Number of interleaved samples currently buffered for output.
    pub(crate) fn output_buffered(&self) -> usize {
        self.buffer.lock().unwrap().len()
    }
    /// Discard all buffered output (a hard cut: Stop/Seek/hard Load).
    pub(crate) fn clear_output(&self) {
        self.buffer.lock().unwrap().clear();
    }
    pub(crate) fn total_secs(&self) -> f64 {
        f64::from_bits(self.total_bits.load(RELAXED))
    }
    pub(crate) fn set_total_secs(&self, s: f64) {
        self.total_bits.store(s.to_bits(), RELAXED);
    }
}
