use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use crate::output::Output;
use crate::shared::{Command, RELAXED, Shared};
use crate::thread::decoder_thread;

/// Errors from setting up the audio output.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("no default output device")]
    NoOutputDevice,
    #[error("default output config: {0}")]
    DefaultConfig(#[from] cpal::DefaultStreamConfigError),
    #[error("supported output configs: {0}")]
    SupportedConfigs(#[from] cpal::SupportedStreamConfigsError),
    #[error("unsupported sample format: {0:?}")]
    UnsupportedFormat(cpal::SampleFormat),
    #[error("output device returned in a different sample rate or channel count")]
    DeviceFormatChanged,
    #[error("build stream: {0}")]
    BuildStream(#[from] cpal::BuildStreamError),
    #[error("play stream: {0}")]
    PlayStream(#[from] cpal::PlayStreamError),
}

/// The audio engine: owns the output stream and decoder thread.
/// Saved state for one DSP plugin, used to restore the chain on launch. Matched
/// to a built-in/external plugin by `name`; unknown names are ignored.
#[derive(Debug, Clone)]
pub struct DspInit {
    pub name: String,
    pub enabled: bool,
    /// Parameter values in the plugin's `params()` order.
    pub params: Vec<f32>,
}

/// What the output callback's own clock has recorded since launch — the
/// late-callback instrument (see [`AudioEngine::callback_timing`]).
///
/// `late` is the count that matters: callbacks that arrived a whole period or
/// more after their predecessor, meaning the device drained audio nobody
/// replaced. The two peaks say which thread is to blame — a `work_peak` near
/// the period is our own fill being slow, a small one under a large `gap_peak`
/// is the callback thread not being scheduled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CallbackTiming {
    /// Output callbacks since launch — the denominator for `late`.
    pub callbacks: u64,
    /// Of those, how many ran late.
    pub late: u64,
    /// Worst gap between two consecutive callbacks, in microseconds.
    pub gap_peak_us: u64,
    /// Worst time spent inside one callback, in microseconds.
    pub work_peak_us: u64,
    /// The device period the two peaks are read against, in microseconds.
    pub period_us: u64,
    /// Smallest lead seen, in microseconds: how much audio the device still had
    /// queued when a callback was entered, so how close it came to running dry.
    /// This is the deadline itself — a `late` count with a lead that never
    /// approached zero means the slips cost nothing. `None` if the device
    /// reports no delay, in which case only the gaps above are available.
    pub lead_min_us: Option<u64>,
}

pub struct AudioEngine {
    tx: Sender<Command>,
    shared: Arc<Shared>,
    // Kept alive for the engine's lifetime; dropping stops playback.
    output: Output,
    _decoder: JoinHandle<()>,
}

impl std::fmt::Debug for AudioEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioEngine")
            .field("out_rate", &self.shared.out_rate)
            .field("out_channels", &self.shared.out_channels)
            .finish_non_exhaustive()
    }
}

impl AudioEngine {
    /// Open the default output device and start the (idle) decoder thread.
    /// `dsp_init` restores the DSP chain (order, enabled flags, parameters);
    /// pass an empty vec to start with all plugins disabled at defaults.
    /// Create the engine on the given output device (`None` = system default,
    /// also used when the named device is gone).
    /// `want_rate` opens the device at that rate where it can manage it —
    /// the playing file's own rate, when the player is following it — instead
    /// of inheriting whatever the device defaults to. The whole pipeline is
    /// sized from the rate that comes back, so changing it means a new engine.
    pub fn new(
        dsp_init: Vec<DspInit>,
        device: Option<&str>,
        want_rate: Option<u32>,
    ) -> Result<Self, AudioError> {
        // The Output stage opens the device and sizes the shared state to it.
        let (output, shared, _active_device) = Output::open(device, want_rate)?;

        let (tx, rx) = mpsc::channel();
        let decoder = {
            let shared = shared.clone();
            thread::Builder::new()
                .name("wac-decoder".into())
                .spawn(move || decoder_thread(rx, shared, dsp_init))
                .expect("spawn decoder thread")
        };

        tracing::info!("audio engine started");
        Ok(Self {
            tx,
            shared,
            output,
            _decoder: decoder,
        })
    }

    /// The available output devices, for the selection UI. On Linux these are
    /// the sound server's sinks — what pavucontrol shows; `exclusive` adds the
    /// raw ALSA cards for bit-perfect output. On Windows and macOS the host's
    /// own device list, which is already the right one.
    pub fn output_devices(exclusive: bool) -> Vec<crate::output::OutputDevice> {
        crate::output::output_devices(exclusive)
    }

    /// Drop the cached device list, so the next call asks the system again.
    pub fn forget_output_devices() {
        crate::output::forget_output_devices();
    }
    /// The output device currently in use, as its id (`None` = system default).
    pub fn active_output_device(&self) -> Option<&str> {
        self.output.active_device()
    }
    /// The hardware behind that device, for display beside the id.
    pub fn active_output_hardware(&self) -> Option<&str> {
        self.output.active_hardware()
    }

    /// Rebuild the output stream if the device dropped it — a PipeWire or
    /// PulseAudio restart, a DAC unplugged, a card suspended. Without this the
    /// stream stays dead for the rest of the session and playback is silent.
    ///
    /// Call it from the UI tick: it costs one relaxed atomic load when the
    /// stream is healthy, and retries with a backoff when it isn't.
    pub fn poll_output(&mut self) {
        self.output.recover();
    }

    /// Whether the output is unrecoverable — the device came back in a
    /// different sample rate or channel count, which the running pipeline is
    /// not built for. Recreating the engine is the only fix.
    pub fn output_lost(&self) -> bool {
        self.output.is_lost()
    }

    /// Load a track (prepared but paused).
    pub fn load(&self, path: impl AsRef<Path>) {
        let _ = self.tx.send(Command::Load(path.as_ref().to_path_buf()));
    }
    /// Start/resume playback. Sets the transport intent synchronously (so the UI
    /// updates immediately); the controller flips the audio-active gate and runs
    /// the fade-in.
    pub fn play(&self) {
        self.shared.intent.store(true, RELAXED);
        let _ = self.tx.send(Command::Play);
    }
    /// Pause playback (keeps position). Intent updates immediately (UI is
    /// instant); the controller fades the audio out, then clears the audio gate.
    pub fn pause(&self) {
        self.shared.intent.store(false, RELAXED);
        let _ = self.tx.send(Command::Pause);
    }
    /// Stop and rewind to the start. Intent updates immediately; the controller
    /// fades out before clearing the gate and resetting position.
    pub fn stop(&self) {
        self.shared.intent.store(false, RELAXED);
        let _ = self.tx.send(Command::Stop);
    }
    /// Seek to `secs` from the start.
    pub fn seek(&self, secs: f64) {
        // Reflect the target position immediately so the UI doesn't snap back
        // to the old position while the decoder thread processes the (async)
        // seek. The decoder re-stores the same value when it drains the command.
        let frames = (secs.max(0.0) * self.shared.out_rate as f64) as u64;
        self.shared.played_frames.store(frames, RELAXED);
        let _ = self.tx.send(Command::Seek(secs));
    }
    /// Queue the next track for gapless playback (`None` clears the queue).
    pub fn enqueue(&self, path: Option<&Path>) {
        let _ = self
            .tx
            .send(Command::Enqueue(path.map(|p| p.to_path_buf())));
    }
    /// How many times the decoder has gaplessly advanced to the queued track.
    pub fn advance_count(&self) -> u64 {
        self.shared.advance_count.load(RELAXED)
    }
    /// Set output volume, clamped to `[0, 1]`.
    pub fn set_volume(&self, v: f32) {
        self.shared
            .volume_bits
            .store(v.clamp(0.0, 1.0).to_bits(), RELAXED);
    }
    /// Set stereo balance, clamped to `[-1, 1]` (0 = centered).
    pub fn set_balance(&self, b: f32) {
        self.shared
            .balance_bits
            .store(b.clamp(-1.0, 1.0).to_bits(), RELAXED);
    }
    /// Set the ReplayGain mode (0 = off, 1 = track, 2 = album).
    pub fn set_replaygain_mode(&self, mode: u8) {
        self.shared
            .replaygain_mode
            .store(mode.min(2) as u32, RELAXED);
    }
    /// Current ReplayGain mode (0 = off, 1 = track, 2 = album).
    pub fn replaygain_mode(&self) -> u8 {
        self.shared.replaygain_mode.load(RELAXED) as u8
    }
    /// Set the ReplayGain preamp in dB (added to the selected gain).
    pub fn set_replaygain_preamp(&self, db: f32) {
        self.shared
            .replaygain_preamp_bits
            .store(db.clamp(-12.0, 12.0).to_bits(), RELAXED);
    }
    /// Current ReplayGain preamp in dB.
    pub fn replaygain_preamp(&self) -> f32 {
        f32::from_bits(self.shared.replaygain_preamp_bits.load(RELAXED))
    }
    /// Set the crossfade length in seconds (0 = disabled ⇒ gapless transitions).
    pub fn set_crossfade_secs(&self, secs: f64) {
        let frames = (secs.max(0.0) * self.shared.out_rate as f64) as u32;
        self.shared.crossfade_frames.store(frames, RELAXED);
    }
    /// Current crossfade length in seconds (0 = disabled).
    pub fn crossfade_secs(&self) -> f64 {
        self.shared.crossfade_frames.load(RELAXED) as f64 / self.shared.out_rate as f64
    }
    /// Set the output buffer depth in milliseconds (clamped ≥ 50 ms). Lower =
    /// lower latency / shorter skip pre-roll; higher = more underrun-resistant.
    pub fn set_output_buffer_ms(&self, ms: u32) {
        let frames = (ms.max(50) as u64 * self.shared.out_rate as u64 / 1000) as u32;
        self.shared.buffer_frames.store(frames.max(1), RELAXED);
    }
    /// Current output buffer depth in milliseconds.
    pub fn output_buffer_ms(&self) -> u32 {
        (self.shared.buffer_frames.load(RELAXED) as u64 * 1000 / self.shared.out_rate.max(1) as u64)
            as u32
    }
    /// Set the manual-skip crossfade length in seconds (0 = hard-cut + fade-in),
    /// independent of the automatic crossfade length.
    pub fn set_crossfade_manual_secs(&self, secs: f64) {
        let frames = (secs.max(0.0) * self.shared.out_rate as f64) as u32;
        self.shared.crossfade_manual_frames.store(frames, RELAXED);
    }
    /// Current manual-skip crossfade length in seconds (0 = disabled).
    pub fn crossfade_manual_secs(&self) -> f64 {
        self.shared.crossfade_manual_frames.load(RELAXED) as f64 / self.shared.out_rate as f64
    }
    /// Set the fade-in length on play (seconds; 0 = instant).
    pub fn set_fade_in_secs(&self, secs: f64) {
        let f = (secs.max(0.0) * self.shared.out_rate as f64) as u32;
        self.shared.fade_in_frames.store(f, RELAXED);
    }
    /// Set the fade-out length on stop (seconds; 0 = instant).
    pub fn set_fade_out_stop_secs(&self, secs: f64) {
        let f = (secs.max(0.0) * self.shared.out_rate as f64) as u32;
        self.shared.fade_out_stop_frames.store(f, RELAXED);
    }
    /// Set the fade-out length on pause (seconds; 0 = instant).
    pub fn set_fade_out_pause_secs(&self, secs: f64) {
        let f = (secs.max(0.0) * self.shared.out_rate as f64) as u32;
        self.shared.fade_out_pause_frames.store(f, RELAXED);
    }
    pub fn fade_in_secs(&self) -> f64 {
        self.shared.fade_in_frames.load(RELAXED) as f64 / self.shared.out_rate as f64
    }
    pub fn fade_out_stop_secs(&self) -> f64 {
        self.shared.fade_out_stop_frames.load(RELAXED) as f64 / self.shared.out_rate as f64
    }
    pub fn fade_out_pause_secs(&self) -> f64 {
        self.shared.fade_out_pause_frames.load(RELAXED) as f64 / self.shared.out_rate as f64
    }
    /// Current output volume.
    pub fn volume(&self) -> f32 {
        self.shared.volume()
    }
    /// Whether the user intends playback (transport state for the UI). Reflects
    /// play/pause/stop immediately, independent of any in-flight audio fade.
    pub fn is_playing(&self) -> bool {
        self.shared.intent.load(RELAXED)
    }
    /// Whether the current track has reached its end.
    pub fn is_finished(&self) -> bool {
        self.shared.decode_done.load(RELAXED) && self.shared.output_buffered() == 0
    }
    /// Current play position in seconds.
    pub fn position_secs(&self) -> f64 {
        self.shared.played_frames.load(RELAXED) as f64 / self.shared.out_rate as f64
    }
    /// Current track duration in seconds (0.0 if unknown / no track).
    pub fn duration_secs(&self) -> f64 {
        self.shared.total_secs()
    }

    /// Output dropouts since launch: `(callbacks, silent frames)`. A callback
    /// counts when the device asked for audio, playback was running, and the
    /// ring could not supply a full period — so the device got silence instead.
    /// Both stay at 0 on a healthy stream; a rising count means the decoder
    /// isn't keeping up and `output_buffer_ms` is the first knob to try.
    pub fn underruns(&self) -> (u64, u64) {
        (
            self.shared.underruns.load(RELAXED),
            self.shared.underrun_frames.load(RELAXED),
        )
    }

    /// Output-callback timing since launch — the late-callback instrument.
    ///
    /// The underrun counters above cannot see this fault: they report a ring
    /// that came up short, and a callback that is not running reports nothing
    /// at all. So the callback times itself against the audio it last delivered.
    pub fn callback_timing(&self) -> CallbackTiming {
        let s = &self.shared;
        CallbackTiming {
            callbacks: s.callbacks.load(RELAXED),
            late: s.late_callbacks.load(RELAXED),
            gap_peak_us: s.callback_gap_peak_us.load(RELAXED),
            work_peak_us: s.callback_work_peak_us.load(RELAXED),
            period_us: s.callback_period_us.load(RELAXED),
            lead_min_us: match s.callback_lead_min_us.load(RELAXED) {
                u64::MAX => None,
                us => Some(us),
            },
        }
    }

    /// Enable or bypass the clip guard — the clamp to [-1, 1] the output stage
    /// applies just before the device. On by default; off hands the samples to
    /// the device exactly as produced (and stops the counters below moving,
    /// since nothing is being clamped to count).
    pub fn set_clip_guard(&self, on: bool) {
        self.shared.clip_guard.store(on, RELAXED);
    }
    /// Whether the clip guard is enabled.
    pub fn clip_guard(&self) -> bool {
        self.shared.clip_guard.load(RELAXED)
    }
    /// Enable or bypass TPDF dither on the integer output path. On by default.
    /// It does nothing at all unless the device negotiated an integer sample
    /// format — the `sample_format` field of the "output stage opened" log line
    /// says which one it got.
    pub fn set_dither(&self, on: bool) {
        self.shared.dither.store(on, RELAXED);
    }
    /// Whether dither is enabled.
    pub fn dither(&self) -> bool {
        self.shared.dither.load(RELAXED)
    }
    /// Clipping since launch: `(frames clamped, peak as a multiple of full
    /// scale)`. A peak of 1.4 means the loudest sample was 40% past full scale —
    /// take that much back out of the EQ preamp or ReplayGain preamp.
    pub fn clipping(&self) -> (u64, f32) {
        (
            self.shared.clipped_frames.load(RELAXED),
            self.shared.clip_peak(),
        )
    }

    /// Enable or bypass the equalizer.
    pub fn set_eq_enabled(&self, on: bool) {
        self.shared.eq_enabled.store(on, RELAXED);
        self.shared.eq_dirty.store(true, RELAXED);
    }
    /// Whether the equalizer is enabled.
    pub fn eq_enabled(&self) -> bool {
        self.shared.eq_enabled.load(RELAXED)
    }
    /// Set band `i`'s gain in dB.
    pub fn set_eq_band(&self, i: usize, db: f32) {
        if let Some(slot) = self.shared.eq_gains.get(i) {
            slot.store(db.to_bits(), RELAXED);
            self.shared.eq_dirty.store(true, RELAXED);
        }
    }
    /// Band `i`'s current gain in dB.
    pub fn eq_band(&self, i: usize) -> f32 {
        self.shared
            .eq_gains
            .get(i)
            .map(|s| f32::from_bits(s.load(RELAXED)))
            .unwrap_or(0.0)
    }
    /// Set the preamp gain in dB.
    pub fn set_eq_preamp(&self, db: f32) {
        self.shared.eq_preamp_bits.store(db.to_bits(), RELAXED);
        self.shared.eq_dirty.store(true, RELAXED);
    }
    /// Current preamp gain in dB.
    pub fn eq_preamp(&self) -> f32 {
        f32::from_bits(self.shared.eq_preamp_bits.load(RELAXED))
    }

    /// Current track's source sample rate in Hz (0 if none).
    pub fn track_sample_rate(&self) -> u32 {
        self.shared.track_rate.load(RELAXED)
    }
    /// Current bitrate in kbps (0 if none). Tracks the local rate while playing
    /// a VBR file; equals the file average on CBR.
    pub fn track_bitrate(&self) -> u32 {
        self.shared.track_kbps.load(RELAXED)
    }

    /// Copy the most recent `n` mono output samples (for the visualizer).
    pub fn peek_samples(&self, n: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(n);
        self.shared.viz.latest(n, &mut out);
        out
    }

    /// Copy the most recent `n` output samples per channel `(left, right)` —
    /// for visualization plugins that want a true stereo waveform/spectrum.
    pub fn peek_stereo(&self, n: usize) -> (Vec<f32>, Vec<f32>) {
        let mut l = Vec::with_capacity(n);
        let mut r = Vec::with_capacity(n);
        self.shared.viz.latest_stereo(n, &mut l, &mut r);
        (l, r)
    }

    /// The output sample rate (Hz), for the visualization `VisData`.
    pub fn output_sample_rate(&self) -> u32 {
        self.shared.out_rate
    }

    /// The DSP plugin chain: `(name, enabled)` per plugin, in order.
    pub fn dsp_plugins(&self) -> Vec<(String, bool)> {
        self.shared.dsp_list.lock().unwrap().clone()
    }
    /// Enable/disable plugin `i`.
    pub fn set_dsp_enabled(&self, i: usize, on: bool) {
        // Update the shared list synchronously so the UI sees it immediately; the
        // audio thread applies the change to the actual chain when it drains this.
        if let Some(slot) = self.shared.dsp_list.lock().unwrap().get_mut(i) {
            slot.1 = on;
        }
        let _ = self.tx.send(Command::DspEnable(i, on));
    }
    /// Swap plugins `a` and `b` (reorder the chain).
    pub fn dsp_swap(&self, a: usize, b: usize) {
        {
            let mut list = self.shared.dsp_list.lock().unwrap();
            if a < list.len() && b < list.len() {
                list.swap(a, b);
            }
        }
        {
            let mut params = self.shared.dsp_params.lock().unwrap();
            if a < params.len() && b < params.len() {
                params.swap(a, b);
            }
        }
        let _ = self.tx.send(Command::DspSwap(a, b));
    }
    /// Parameters of plugin `i`.
    pub fn dsp_params(&self, i: usize) -> Vec<dsp::Param> {
        self.shared
            .dsp_params
            .lock()
            .unwrap()
            .get(i)
            .cloned()
            .unwrap_or_default()
    }
    /// Set parameter `param` of plugin `plugin` to `value`.
    pub fn set_dsp_param(&self, plugin: usize, param: usize, value: f32) {
        // Mirror into the shared snapshot synchronously (UI reads it immediately).
        if let Some(p) = self
            .shared
            .dsp_params
            .lock()
            .unwrap()
            .get_mut(plugin)
            .and_then(|ps| ps.get_mut(param))
        {
            p.value = value.clamp(p.min, p.max);
        }
        let _ = self.tx.send(Command::DspParam(plugin, param, value));
    }
}
