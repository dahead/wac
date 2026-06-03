//! Audio engine (phase: Playback, then Tone, Spectrum).
//!
//! Decodes MP3 via `symphonia` into a ring buffer feeding `cpal` output on a
//! dedicated decoder thread. Chain order: decode → resample (windowed-sinc) →
//! EQ → DSP plugins → buffer → output. The visualizer PCM tap reads from the
//! output callback.
//!
//! [`AudioEngine`] lives on the UI thread and sends [`Command`]s to the decoder
//! thread; volume is a lock-free atomic read directly by the output callback.

mod decode;
mod eq;
mod resample;
mod viz;

pub use eq::{BANDS as EQ_BANDS, FREQS as EQ_FREQS, GAIN_DB_RANGE as EQ_GAIN_DB_RANGE};
pub use viz::Analyzer;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub use decode::{DecodeError, DecodeStats, TrackMeta, duration_secs, probe, read_meta};
pub use dsp::Param;

const RELAXED: Ordering = Ordering::Relaxed;

/// Errors from setting up the audio output.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("no default output device")]
    NoOutputDevice,
    #[error("default output config: {0}")]
    DefaultConfig(#[from] cpal::DefaultStreamConfigError),
    #[error("unsupported sample format: {0:?}")]
    UnsupportedFormat(cpal::SampleFormat),
    #[error("build stream: {0}")]
    BuildStream(#[from] cpal::BuildStreamError),
    #[error("play stream: {0}")]
    PlayStream(#[from] cpal::PlayStreamError),
}

/// Commands from the UI thread to the decoder thread.
enum Command {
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
struct Shared {
    /// Whether playback is active (gates both the decoder and the output callback).
    playing: AtomicBool,
    /// Set when the current track has been fully *decoded* (EOF). The track is
    /// only truly *finished* once this is set and the output buffer is drained.
    decode_done: AtomicBool,
    /// Output gain in `[0, 1]`, stored as `f32` bits.
    volume_bits: AtomicU32,
    /// Stereo balance in `[-1, 1]` (0 = centered), stored as `f32` bits.
    balance_bits: AtomicU32,
    /// Whether ReplayGain normalization is applied.
    replaygain_enabled: AtomicBool,
    /// Current track's ReplayGain track gain in dB (`f32` bits; 0 if untagged).
    replaygain_db: AtomicU32,
    /// Frames emitted by the output callback (for the play position).
    played_frames: AtomicU64,
    /// Incremented each time the decoder flows gaplessly into the queued track,
    /// so the UI can sync the playlist's current index.
    advance_count: AtomicU64,
    /// Current track duration in seconds, stored as `f64` bits.
    total_bits: AtomicU64,
    /// Decoded, resampled, interleaved samples awaiting output.
    buffer: std::sync::Mutex<VecDeque<f32>>,
    /// Mono tap of recently-output samples, for the visualizer.
    viz: std::sync::Mutex<viz::VizRing>,
    out_rate: u32,
    out_channels: usize,

    // --- EQ settings (read by the decoder thread when `eq_dirty` is set) ---
    eq_enabled: AtomicBool,
    eq_preamp_bits: AtomicU32,
    eq_gains: [AtomicU32; eq::BANDS],
    eq_dirty: AtomicBool,

    /// Published plugin chain: `(name, enabled)` per plugin, in order. Written by
    /// the decoder thread, read by the UI.
    dsp_list: std::sync::Mutex<Vec<(String, bool)>>,
    /// Published plugin parameters, per plugin (parallel to `dsp_list`).
    dsp_params: std::sync::Mutex<Vec<Vec<dsp::Param>>>,

    /// Current track's source sample rate (Hz) and average bitrate (kbps), for
    /// the main-window readout. Set on load.
    track_rate: AtomicU32,
    track_kbps: AtomicU32,
}

impl Shared {
    fn new(out_rate: u32, out_channels: usize) -> Self {
        Self {
            playing: AtomicBool::new(false),
            decode_done: AtomicBool::new(false),
            volume_bits: AtomicU32::new(1.0f32.to_bits()),
            balance_bits: AtomicU32::new(0.0f32.to_bits()),
            replaygain_enabled: AtomicBool::new(false),
            replaygain_db: AtomicU32::new(0.0f32.to_bits()),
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
    fn channel_gains(&self) -> (f32, f32) {
        let b = f32::from_bits(self.balance_bits.load(RELAXED));
        (1.0 - b.max(0.0), 1.0 + b.min(0.0))
    }

    /// Linear output multiplier from ReplayGain (1.0 when disabled or untagged),
    /// clamped to ±~12 dB to bound boost/clipping.
    fn replaygain_gain(&self) -> f32 {
        if self.replaygain_enabled.load(RELAXED) {
            let db = f32::from_bits(self.replaygain_db.load(RELAXED));
            10.0f32.powf(db / 20.0).clamp(0.1, 4.0)
        } else {
            1.0
        }
    }

    fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(RELAXED))
    }
    fn total_secs(&self) -> f64 {
        f64::from_bits(self.total_bits.load(RELAXED))
    }
    fn set_total_secs(&self, s: f64) {
        self.total_bits.store(s.to_bits(), RELAXED);
    }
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

pub struct AudioEngine {
    tx: Sender<Command>,
    shared: Arc<Shared>,
    // Kept alive for the engine's lifetime; dropping stops playback.
    _stream: cpal::Stream,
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
    pub fn new(dsp_init: Vec<DspInit>) -> Result<Self, AudioError> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or(AudioError::NoOutputDevice)?;
        let supported = device.default_output_config()?;
        let sample_format = supported.sample_format();
        let out_rate = supported.sample_rate();
        let out_channels = supported.channels() as usize;
        let config: cpal::StreamConfig = supported.config();

        let shared = Arc::new(Shared::new(out_rate, out_channels));

        let stream = {
            let shared = shared.clone();
            match sample_format {
                cpal::SampleFormat::F32 => build_stream::<f32>(&device, &config, shared),
                cpal::SampleFormat::I16 => build_stream::<i16>(&device, &config, shared),
                cpal::SampleFormat::U16 => build_stream::<u16>(&device, &config, shared),
                other => return Err(AudioError::UnsupportedFormat(other)),
            }?
        };
        stream.play()?;

        let (tx, rx) = mpsc::channel();
        let decoder = {
            let shared = shared.clone();
            thread::Builder::new()
                .name("wac-decoder".into())
                .spawn(move || decoder_thread(rx, shared, dsp_init))
                .expect("spawn decoder thread")
        };

        tracing::info!(
            out_rate,
            out_channels,
            ?sample_format,
            "audio engine started"
        );
        Ok(Self {
            tx,
            shared,
            _stream: stream,
            _decoder: decoder,
        })
    }

    /// Load a track (prepared but paused).
    pub fn load(&self, path: impl AsRef<Path>) {
        let _ = self.tx.send(Command::Load(path.as_ref().to_path_buf()));
    }
    /// Start/resume playback. Updates `playing` synchronously so the UI sees it
    /// immediately; the decoder thread fills the buffer.
    pub fn play(&self) {
        self.shared.playing.store(true, RELAXED);
        let _ = self.tx.send(Command::Play);
    }
    /// Pause playback (keeps position).
    pub fn pause(&self) {
        self.shared.playing.store(false, RELAXED);
        let _ = self.tx.send(Command::Pause);
    }
    /// Stop and rewind to the start.
    pub fn stop(&self) {
        self.shared.playing.store(false, RELAXED);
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
    /// Enable or disable ReplayGain loudness normalization.
    pub fn set_replaygain_enabled(&self, on: bool) {
        self.shared.replaygain_enabled.store(on, RELAXED);
    }
    /// Whether ReplayGain normalization is enabled.
    pub fn replaygain_enabled(&self) -> bool {
        self.shared.replaygain_enabled.load(RELAXED)
    }
    /// Current output volume.
    pub fn volume(&self) -> f32 {
        self.shared.volume()
    }
    /// Whether playback is currently active.
    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(RELAXED)
    }
    /// Whether the current track has reached its end.
    pub fn is_finished(&self) -> bool {
        self.shared.decode_done.load(RELAXED) && self.shared.buffer.lock().unwrap().is_empty()
    }
    /// Current play position in seconds.
    pub fn position_secs(&self) -> f64 {
        self.shared.played_frames.load(RELAXED) as f64 / self.shared.out_rate as f64
    }
    /// Current track duration in seconds (0.0 if unknown / no track).
    pub fn duration_secs(&self) -> f64 {
        self.shared.total_secs()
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
        self.shared.viz.lock().unwrap().latest(n, &mut out);
        out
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

/// The user plugin directory: `%APPDATA%\wac\plugins` on Windows, else
/// `~/.config/wac/plugins/` (honoring `XDG_CONFIG_HOME`).
#[cfg(windows)]
fn plugin_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("wac")
        .join("plugins")
}

#[cfg(not(windows))]
fn plugin_dir() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"));
    base.join("wac").join("plugins")
}

/// Build a typed cpal output stream whose callback drains the shared buffer.
fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::SizedSample + cpal::FromSample<f32> + Send + 'static,
{
    let channels = shared.out_channels;
    device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| fill(data, &shared, channels),
        |err| tracing::error!(?err, "audio output stream error"),
        None,
    )
}

/// Output callback: emit volume-scaled samples while playing, else silence.
fn fill<T>(data: &mut [T], shared: &Shared, channels: usize)
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let silence = T::from_sample(0.0f32);
    let mut written = 0;

    if shared.playing.load(RELAXED) {
        let vol = shared.volume() * shared.replaygain_gain();
        let (lg, rg) = shared.channel_gains();
        let mut buf = shared.buffer.lock().unwrap();
        let mut viz = shared.viz.lock().unwrap();
        let mut frame_sum = 0.0f32;
        let mut ch_i = 0usize;
        for slot in data.iter_mut() {
            match buf.pop_front() {
                Some(s) => {
                    // Balance: attenuate the L/R channels (channels 0/1) of each
                    // frame; leave any further channels unchanged.
                    let bal = match ch_i {
                        0 => lg,
                        1 => rg,
                        _ => 1.0,
                    };
                    let v = s * vol * bal;
                    *slot = T::from_sample(v);
                    frame_sum += v;
                    ch_i += 1;
                    if ch_i == channels {
                        viz.push(frame_sum / channels as f32);
                        frame_sum = 0.0;
                        ch_i = 0;
                    }
                    written += 1;
                }
                None => break, // underrun
            }
        }
        drop(viz);
        drop(buf);
        let frames = (written / channels) as u64;
        if frames > 0 {
            shared.played_frames.fetch_add(frames, RELAXED);
        }
    }

    for slot in data.iter_mut().skip(written) {
        *slot = silence;
    }
}

/// Decoder thread: services commands and keeps the buffer topped up.
fn decoder_thread(rx: mpsc::Receiver<Command>, shared: Arc<Shared>, dsp_init: Vec<DspInit>) {
    let out_rate = shared.out_rate;
    let out_ch = shared.out_channels;
    // Keep roughly half a second buffered.
    let target = (out_rate as usize) * out_ch / 2;

    let mut dec: Option<decode::Decoder> = None;
    let mut res: Option<resample::Resampler> = None;
    // Next track queued for gapless playback (set by Command::Enqueue).
    let mut next: Option<PathBuf> = None;
    let mut eq = eq::Eq::new(out_rate, out_ch);
    let mut scratch: Vec<f32> = Vec::new();

    // Build the DSP chain: built-in plugins + any external `.so`s, then publish.
    // All start disabled; the user toggles them in the DSP plugins window.
    let mut dsp = dsp::DspHost::new();
    dsp.add(Box::new(dsp::Gain::default()));
    dsp.add(Box::new(dsp::BassBoost::new()));
    dsp.add(Box::new(dsp::TrebleBoost::new()));
    dsp.add(Box::new(dsp::Overdrive::default()));
    dsp.add(Box::new(dsp::Bitcrusher::default()));
    dsp.add(Box::new(dsp::Echo::new()));
    dsp.add(Box::new(dsp::Chorus::new()));
    dsp.add(Box::new(dsp::Flanger::new()));
    dsp.add(Box::new(dsp::Phaser::new()));
    dsp.add(Box::new(dsp::Reverb::default()));
    dsp.add(Box::new(dsp::Compressor::new()));
    dsp.add(Box::new(dsp::Limiter::new()));
    dsp.add(Box::new(dsp::NoiseGate::new()));
    dsp.add(Box::new(dsp::StereoWidener::default()));
    dsp.add(Box::new(dsp::VocalRemover::new()));
    dsp.add(Box::new(dsp::Mono::new()));
    dsp.load_dir(&plugin_dir());
    // Restore the saved chain: reorder plugins into the saved order (by name),
    // then apply each one's enabled flag and parameter values. Names not present
    // (e.g. an external plugin that's gone) are skipped; new plugins not in the
    // saved state drift to the end, disabled.
    for (target, init) in dsp_init.iter().enumerate() {
        let names = dsp.list();
        if let Some(cur) = (target..names.len()).find(|&j| names[j].0 == init.name)
            && cur != target
        {
            dsp.swap(target, cur);
        }
    }
    {
        let names = dsp.list();
        for init in &dsp_init {
            if let Some(idx) = names.iter().position(|(n, _)| *n == init.name) {
                dsp.set_enabled(idx, init.enabled);
                for (pi, &val) in init.params.iter().enumerate() {
                    dsp.set_param(idx, pi, val);
                }
            }
        }
    }
    *shared.dsp_list.lock().unwrap() = dsp.list();
    *shared.dsp_params.lock().unwrap() = dsp.all_params();

    // Throttle the bitrate readout: it would otherwise update on every decoded
    // packet (many per second on VBR), too fast to read.
    let mut next_kbps_at = Instant::now();

    loop {
        // Drain pending commands.
        loop {
            match rx.try_recv() {
                // Enqueue owns the decoder-thread-local `next` slot.
                Ok(Command::Enqueue(p)) => next = p,
                Ok(cmd) => {
                    handle_command(cmd, &shared, out_rate, out_ch, &mut dec, &mut res, &mut dsp)
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }

        // Reload EQ settings if they changed.
        if shared.eq_dirty.swap(false, RELAXED) {
            eq.set_enabled(shared.eq_enabled.load(RELAXED));
            eq.set_preamp_db(f32::from_bits(shared.eq_preamp_bits.load(RELAXED)));
            let gains: [f32; eq::BANDS] =
                std::array::from_fn(|i| f32::from_bits(shared.eq_gains[i].load(RELAXED)));
            eq.set_gains(&gains);
        }

        let playing = shared.playing.load(RELAXED);
        let buffered = shared.buffer.lock().unwrap().len();

        if playing && dec.is_some() && buffered < target {
            let in_ch = dec.as_ref().unwrap().channels;
            let produced = dec
                .as_mut()
                .unwrap()
                .next_chunk()
                .map(|chunk| {
                    scratch.clear();
                    res.as_mut().unwrap().process(chunk, in_ch, &mut scratch);
                })
                .is_some();
            if produced {
                // Live bitrate readout (tracks VBR; equals the average on CBR),
                // refreshed at a readable cadence rather than every packet.
                let now = Instant::now();
                if now >= next_kbps_at {
                    shared
                        .track_kbps
                        .store(dec.as_ref().unwrap().live_kbps(), RELAXED);
                    next_kbps_at = now + Duration::from_millis(700);
                }
                // Chain: decode → resample → EQ → DSP → buffer.
                eq.process(&mut scratch);
                dsp.process(&mut scratch, out_rate, out_ch);
                shared.buffer.lock().unwrap().extend(scratch.drain(..));
            } else if let Some(path) = next.take() {
                // Gapless: flow straight into the queued track without clearing
                // the buffered tail. Position resets to the new track; the UI
                // syncs its current index via `advance_count`.
                if open_track(&path, &shared, out_rate, out_ch, &mut dec, &mut res, false) {
                    shared.advance_count.fetch_add(1, RELAXED);
                } else {
                    shared.decode_done.store(true, RELAXED);
                    dec = None;
                    res = None;
                }
            } else {
                // Decoder reached EOF with nothing queued. Keep `playing` set so
                // the buffered tail plays out; the track is "finished" once that
                // buffer drains.
                shared.decode_done.store(true, RELAXED);
                dec = None;
                res = None;
            }
        } else {
            thread::sleep(Duration::from_millis(3));
        }
    }
}

/// Open `path` into `dec`/`res` and publish its metadata. With `clear`, wipes the
/// output buffer (a hard load); gapless transitions pass `clear = false` to keep
/// the buffered tail of the previous track playing. Returns whether it opened.
fn open_track(
    path: &Path,
    shared: &Shared,
    out_rate: u32,
    out_ch: usize,
    dec: &mut Option<decode::Decoder>,
    res: &mut Option<resample::Resampler>,
    clear: bool,
) -> bool {
    match decode::Decoder::open(path) {
        Ok(d) => {
            shared.set_total_secs(d.total_secs);
            shared.track_rate.store(d.sample_rate, RELAXED);
            shared.track_kbps.store(d.bitrate_kbps, RELAXED);
            shared.played_frames.store(0, RELAXED);
            shared.decode_done.store(false, RELAXED);
            if clear {
                shared.buffer.lock().unwrap().clear();
            }
            *res = Some(resample::Resampler::new(d.sample_rate, out_rate, out_ch));
            // ReplayGain track gain for this file (0 dB when untagged).
            let rg_db = decode::read_replaygain(path).unwrap_or(0.0);
            shared.replaygain_db.store(rg_db.to_bits(), RELAXED);
            tracing::info!(path = %path.display(), rate = d.sample_rate,
                channels = d.channels, secs = d.total_secs, replaygain_db = rg_db,
                "loaded track");
            *dec = Some(d);
            true
        }
        Err(e) => {
            tracing::error!(path = %path.display(), error = %e, "failed to open track");
            false
        }
    }
}

fn handle_command(
    cmd: Command,
    shared: &Shared,
    out_rate: u32,
    out_ch: usize,
    dec: &mut Option<decode::Decoder>,
    res: &mut Option<resample::Resampler>,
    dsp: &mut dsp::DspHost,
) {
    match cmd {
        // A hard load: clear the buffer so the new track starts immediately.
        // (Don't touch `playing` — play()/pause() own it.)
        Command::Load(path) => {
            open_track(&path, shared, out_rate, out_ch, dec, res, true);
        }
        // Enqueue is handled in the decoder loop (it owns the `next` slot).
        Command::Enqueue(_) => {}
        Command::Play => {
            if dec.is_some() {
                shared.playing.store(true, RELAXED);
            }
        }
        Command::Pause => shared.playing.store(false, RELAXED),
        Command::Stop => {
            shared.playing.store(false, RELAXED);
            shared.decode_done.store(false, RELAXED);
            shared.buffer.lock().unwrap().clear();
            shared.played_frames.store(0, RELAXED);
            if let (Some(d), Some(r)) = (dec.as_mut(), res.as_mut()) {
                d.seek(0.0);
                *r = resample::Resampler::new(d.sample_rate, out_rate, out_ch);
            }
        }
        Command::Seek(secs) => {
            if let (Some(d), Some(r)) = (dec.as_mut(), res.as_mut()) {
                d.seek(secs);
                shared.buffer.lock().unwrap().clear();
                *r = resample::Resampler::new(d.sample_rate, out_rate, out_ch);
                shared
                    .played_frames
                    .store((secs.max(0.0) * out_rate as f64) as u64, RELAXED);
            }
        }
        Command::DspEnable(i, on) => {
            dsp.set_enabled(i, on);
            *shared.dsp_list.lock().unwrap() = dsp.list();
        }
        Command::DspSwap(a, b) => {
            dsp.swap(a, b);
            *shared.dsp_list.lock().unwrap() = dsp.list();
            *shared.dsp_params.lock().unwrap() = dsp.all_params();
        }
        Command::DspParam(plugin, param, value) => {
            dsp.set_param(plugin, param, value);
            // Re-publish this plugin's params so the snapshot matches its clamping.
            if let Some(slot) = shared.dsp_params.lock().unwrap().get_mut(plugin) {
                *slot = dsp.params(plugin);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_pans_to_the_correct_channel() {
        let s = Shared::new(44_100, 2);
        s.balance_bits.store((-1.0f32).to_bits(), RELAXED);
        assert_eq!(s.channel_gains(), (1.0, 0.0)); // full left
        s.balance_bits.store(1.0f32.to_bits(), RELAXED);
        assert_eq!(s.channel_gains(), (0.0, 1.0)); // full right
        s.balance_bits.store(0.0f32.to_bits(), RELAXED);
        assert_eq!(s.channel_gains(), (1.0, 1.0)); // centered
    }
}
