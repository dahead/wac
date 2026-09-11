//! The **Output stage**: owns the cpal device stream and (via [`Shared`]) the
//! PCM ring buffer + play timing. This mirrors Winamp's output plugin — the one
//! stage that owns buffering, which is what makes fades/crossfade tractable. The
//! decoder-thread controller produces interleaved samples and hands them to the
//! buffer ([`Shared::push_output`]); this stage drains them to the device,
//! applying volume · balance · master-fade.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::engine::AudioError;
use crate::shared::{RELAXED, Shared};

/// Delay before the first reopen attempt after a stream dies, and the ceiling
/// the backoff doubles up to. A PipeWire restart is usually back within a
/// second; a device that is gone for good must not be hammered.
const RETRY_MIN: Duration = Duration::from_millis(200);
const RETRY_MAX: Duration = Duration::from_secs(5);

/// How long playback may sit still, with audio buffered and ready to go out,
/// before the stream is presumed dead. Well clear of any device period, and
/// short enough that a recovery costs well under a second of audio.
const STALL_TIMEOUT: Duration = Duration::from_millis(500);

/// Handle to the running output device. Dropping it stops playback.
///
/// The stream can die under the player — a PipeWire or PulseAudio restart, a
/// USB DAC unplugged, a card suspended. Whatever the cause, the stream stays
/// dead and so does playback, for the rest of the session. [`Output::recover`],
/// called from the UI thread's tick, rebuilds it.
///
/// Two things trigger that, because one is not enough. cpal's error callback
/// raises [`Output::failed`] — but it does not always fire: measured on
/// PipeWire 1.4 (ALSA backend), restarting the server mid-playback silently
/// stops the callbacks and reports nothing at all. So the authority is the
/// watchdog in [`Output::stalled`], which watches the symptom itself — the
/// play clock standing still while audio waits in the ring — instead of
/// trusting the device to announce its own death.
pub(crate) struct Output {
    /// `None` between a stream dying and the next successful reopen.
    stream: Option<cpal::Stream>,
    /// Raised by the stream's error callback, when it fires at all.
    failed: Arc<AtomicBool>,
    shared: Arc<Shared>,
    /// The device *requested* at startup (`None` = follow the system default).
    /// Reopening resolves it again the same way the first open did, so a device
    /// that comes back is picked up again.
    want: Option<String>,
    /// The device actually open (`None` = system default).
    active: Option<String>,
    /// Earliest next reopen attempt, and the current backoff.
    retry_at: Instant,
    backoff: Duration,
    /// Watchdog: the last play position seen, and when it last moved.
    last_played: u64,
    last_progress: Instant,
    /// The device came back in a different sample rate or channel count. The
    /// whole pipeline — resamplers, buffer sizing, the played-frames clock — is
    /// built around the format opened at startup, so it cannot be adopted
    /// without rebuilding the engine. Retrying is pointless; stop.
    lost: bool,
}

/// Names of the available output devices (for the device-selection UI).
pub(crate) fn output_device_names() -> Vec<String> {
    let host = cpal::default_host();
    match host.output_devices() {
        Ok(devs) => devs
            .filter_map(|d| d.description().ok().map(|desc| desc.name().to_string()))
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "could not enumerate output devices");
            Vec::new()
        }
    }
}

/// Resolve the output device to open: `want` by name, else the system default.
/// Returns the device and the name actually opened (`None` = system default).
fn resolve_device(want: Option<&str>) -> Result<(cpal::Device, Option<String>), AudioError> {
    let host = cpal::default_host();
    if let Some(name) = want {
        let found = host.output_devices().ok().and_then(|mut ds| {
            ds.find(|d| {
                d.description()
                    .ok()
                    .map(|desc| desc.name().to_string())
                    .as_deref()
                    == Some(name)
            })
        });
        if let Some(d) = found {
            return Ok((d, Some(name.to_string())));
        }
        tracing::warn!(
            device = name,
            "requested output device not found; using default"
        );
    }
    let device = host
        .default_output_device()
        .ok_or(AudioError::NoOutputDevice)?;
    Ok((device, None))
}

impl Output {
    /// Open an output device, size a [`Shared`] to its rate/channels, and start
    /// the (idle) output stream. `want` selects a device by name; `None` (or an
    /// unknown name) uses the system default. Returns the stage handle, the
    /// shared state, and the name actually opened (`None` = system default).
    pub(crate) fn open(
        want: Option<&str>,
    ) -> Result<(Self, Arc<Shared>, Option<String>), AudioError> {
        let (device, active) = resolve_device(want)?;
        let supported = device.default_output_config()?;
        let out_rate = supported.sample_rate();
        let out_channels = supported.channels() as usize;

        let shared = Arc::new(Shared::new(out_rate, out_channels));
        let failed = Arc::new(AtomicBool::new(false));
        let stream = start_stream(&device, &supported, shared.clone(), failed.clone())?;

        tracing::info!(
            out_rate,
            out_channels,
            sample_format = ?supported.sample_format(),
            device = active.as_deref().unwrap_or("<default>"),
            "output stage opened"
        );
        Ok((
            Self {
                stream: Some(stream),
                failed,
                shared: shared.clone(),
                want: want.map(str::to_string),
                active: active.clone(),
                retry_at: Instant::now(),
                backoff: RETRY_MIN,
                last_played: 0,
                last_progress: Instant::now(),
                lost: false,
            },
            shared,
            active,
        ))
    }

    /// The device currently open (`None` = system default). Can change across a
    /// recovery, if the configured device was gone and the default stood in.
    pub(crate) fn active_device(&self) -> Option<&str> {
        self.active.as_deref()
    }

    /// Whether the output is gone for good — the device returned in a format
    /// this engine cannot adopt. Only a new engine fixes that.
    pub(crate) fn is_lost(&self) -> bool {
        self.lost
    }

    /// Has playback stopped moving while audio is buffered and waiting?
    ///
    /// This is the reliable death signal. It watches the play clock rather than
    /// the device: if the ring holds samples and the output is active, the
    /// callback must be consuming them, so a clock that has not moved for
    /// [`STALL_TIMEOUT`] means the callback is no longer running. Deliberately
    /// blind to the cases that look similar but are not faults — stopped or
    /// paused (`active` is clear) and a starved ring (nothing to play, which
    /// the underrun counters cover instead).
    fn stalled(&mut self, now: Instant) -> bool {
        let played = self.shared.played_frames.load(RELAXED);
        if played != self.last_played {
            self.last_played = played;
            self.last_progress = now;
            return false;
        }
        if !self.shared.active.load(RELAXED) || self.shared.output_buffered() == 0 {
            self.last_progress = now;
            return false;
        }
        now.duration_since(self.last_progress) >= STALL_TIMEOUT
    }

    /// Rebuild the stream if it died. Cheap enough to call from every UI tick:
    /// a couple of relaxed atomic loads while the stream is healthy.
    pub(crate) fn recover(&mut self) {
        if self.lost {
            return;
        }
        let now = Instant::now();
        let stalled = self.stalled(now);
        let reported = self.failed.load(RELAXED);
        if !stalled && !reported {
            return;
        }
        if now < self.retry_at {
            return;
        }
        if stalled && !reported {
            tracing::warn!(
                stalled_ms = now.duration_since(self.last_progress).as_millis() as u64,
                buffered = self.shared.output_buffered(),
                "output stopped consuming audio without reporting an error"
            );
        }
        // Release the dead stream before touching the device again.
        self.stream = None;
        // Clear first: a stream that fails again during or right after the
        // rebuild must leave the flag raised, not have it cleared underneath it.
        self.failed.store(false, RELAXED);

        match self.reopen() {
            Ok(()) => {
                self.backoff = RETRY_MIN;
                self.retry_at = now;
                // Give the new stream a fresh window before judging it stalled.
                self.last_progress = now;
                tracing::info!(
                    device = self.active.as_deref().unwrap_or("<default>"),
                    "output stream recovered"
                );
            }
            Err(e) => {
                self.failed.store(true, RELAXED);
                self.retry_at = now + self.backoff;
                self.last_progress = now;
                tracing::warn!(
                    error = %e,
                    retry_in_ms = self.backoff.as_millis() as u64,
                    "output stream is down; reopening failed"
                );
                self.backoff = (self.backoff * 2).min(RETRY_MAX);
            }
        }
    }

    /// One reopen attempt. Refuses a device whose format no longer matches the
    /// one the pipeline was built for.
    fn reopen(&mut self) -> Result<(), AudioError> {
        let (device, active) = resolve_device(self.want.as_deref())?;
        let supported = device.default_output_config()?;
        let rate = supported.sample_rate();
        let channels = supported.channels() as usize;
        if rate != self.shared.out_rate || channels != self.shared.out_channels {
            self.lost = true;
            tracing::error!(
                was_rate = self.shared.out_rate,
                was_channels = self.shared.out_channels,
                now_rate = rate,
                now_channels = channels,
                "output device returned in a different format; \
                 restart playback to pick it up"
            );
            return Err(AudioError::DeviceFormatChanged);
        }
        let stream = start_stream(
            &device,
            &supported,
            self.shared.clone(),
            self.failed.clone(),
        )?;
        self.stream = Some(stream);
        self.active = active;
        Ok(())
    }
}

/// Build and start a stream for `supported`'s sample format.
fn start_stream(
    device: &cpal::Device,
    supported: &cpal::SupportedStreamConfig,
    shared: Arc<Shared>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, AudioError> {
    let config: cpal::StreamConfig = supported.config();
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => build_stream::<f32>(device, &config, shared, failed),
        cpal::SampleFormat::I16 => build_stream::<i16>(device, &config, shared, failed),
        cpal::SampleFormat::U16 => build_stream::<u16>(device, &config, shared, failed),
        other => return Err(AudioError::UnsupportedFormat(other)),
    }?;
    stream.play()?;
    Ok(stream)
}

/// Conversion from the mixer's `f32` to the device's sample type.
///
/// Not `dasp`'s: its `f32` → `i16` is `(s * 32_768.0) as i16`, which rounds
/// toward zero, so every integer sample is biased by up to half an LSB towards
/// silence. Rounding to nearest costs one instruction and removes the bias. The
/// cast saturates either way, so full scale lands on the end stop rather than
/// wrapping — with the clip guard off, that is the only thing bounding it.
trait OutSample: cpal::SizedSample + Send + 'static {
    fn from_f32(v: f32) -> Self;
}

impl OutSample for f32 {
    fn from_f32(v: f32) -> Self {
        v
    }
}

impl OutSample for i16 {
    fn from_f32(v: f32) -> Self {
        (v * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16
    }
}

impl OutSample for u16 {
    fn from_f32(v: f32) -> Self {
        // Same value, shifted to unsigned mid-scale.
        (i32::from(i16::from_f32(v)) + 32_768) as u16
    }
}

/// Build a typed cpal output stream whose callback drains the shared buffer.
fn build_stream<T: OutSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Arc<Shared>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let channels = shared.out_channels;
    // Reused per-callback f32 staging buffer the ring is drained into. Grows to
    // the device's period size on the first callback, then never reallocates.
    let mut staging: Vec<f32> = Vec::new();
    device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            fill(data, &shared, channels, &mut staging)
        },
        // Realtime context: raise the flag and nothing else. `Output::recover`
        // does the reopening from the UI thread.
        move |err| {
            tracing::error!(?err, "audio output stream error");
            failed.store(true, RELAXED);
        },
        None,
    )
}

/// Output callback: emit gain-scaled samples while playing, else silence.
fn fill<T: OutSample>(data: &mut [T], shared: &Shared, channels: usize, staging: &mut Vec<f32>) {
    let silence = T::from_f32(0.0);
    let mut written = 0;

    if shared.active.load(RELAXED) {
        // ReplayGain is applied per-feed in the controller; here we apply volume,
        // balance, and the master fade — ramped per frame toward its target so
        // play/stop/pause fades stay smooth across the buffered tail.
        let vol = shared.volume();
        let (lg, rg) = shared.channel_gains();
        let mut mg = shared.master_gain();
        let target = shared.master_target();
        let step = shared.master_step();
        // Clip guard: the last stage before the device. Read once per callback,
        // and its counters accumulated locally — the realtime thread touches the
        // atomics once at the end, not once per clamped sample.
        let guard = shared.clip_guard.load(RELAXED);
        let mut clipped_frames = 0u64;
        let mut clip_peak = 0.0f32;
        staging.resize(data.len(), 0.0);
        // One bulk lock-free drain. The controller pushes whole frames, so this
        // yields whole frames; anything short is an underrun (rest stays silent).
        let got = shared.buffer.pop(staging);
        let frames = got / channels;
        for f in 0..frames {
            let base = f * channels;
            let mut frame_l = 0.0f32;
            let mut frame_r = 0.0f32;
            let mut frame_clipped = false;
            for c in 0..channels {
                // Balance: attenuate the L/R channels (channels 0/1) of each
                // frame; leave any further channels unchanged.
                let bal = match c {
                    0 => lg,
                    1 => rg,
                    _ => 1.0,
                };
                let mut v = staging[base + c] * vol * mg * bal;
                // Bound the accumulated gain (EQ preamp + bands, ReplayGain
                // preamp, the DSP chain) before it leaves the process. Without
                // this the overshoot is still clipped, just by the sample cast
                // or by the server — hard clipping either way, and unmeasured.
                if guard && !(-1.0..=1.0).contains(&v) {
                    clip_peak = clip_peak.max(v.abs());
                    frame_clipped = true;
                    v = v.clamp(-1.0, 1.0);
                }
                data[base + c] = T::from_f32(v);
                // Tap left/right for the stereo visualizer; mono output (1ch)
                // feeds both channels the same value. Post-clamp, so the
                // visualizer shows what the device actually got.
                match c {
                    0 => {
                        frame_l = v;
                        if channels == 1 {
                            frame_r = v;
                        }
                    }
                    1 => frame_r = v,
                    _ => {}
                }
            }
            // Lock-free tap write — never blocks the realtime thread.
            shared.viz.push(frame_l, frame_r);
            clipped_frames += u64::from(frame_clipped);
            // Advance the master-gain ramp one frame toward target.
            if mg < target {
                mg = (mg + step).min(target);
            } else if mg > target {
                mg = (mg - step).max(target);
            }
        }
        written = frames * channels;
        shared.set_master_gain(mg);
        if clipped_frames > 0 {
            shared.record_clipping(clipped_frames, clip_peak);
        }
        if frames > 0 {
            shared.played_frames.fetch_add(frames as u64, RELAXED);
        }
        // Starvation check. A short drain while audio is flowing and the track
        // still has material to come is a real dropout; count it so it stops
        // being invisible. Two exclusions keep the count meaningful:
        // `decode_done` (the tail of the last track legitimately runs dry) and
        // `played_frames == 0` (the one-off starve between Play and the
        // controller's first block, inaudible because the fade is still at 0).
        // Atomics only — the realtime thread must not log; the controller does
        // that from these counters.
        if written < data.len()
            && !shared.decode_done.load(RELAXED)
            && shared.played_frames.load(RELAXED) > 0
        {
            shared.underruns.fetch_add(1, RELAXED);
            shared
                .underrun_frames
                .fetch_add(((data.len() - written) / channels) as u64, RELAXED);
        }
    }

    for slot in data.iter_mut().skip(written) {
        *slot = silence;
    }
}

#[cfg(test)]
mod tests {
    use super::{OutSample, fill};
    use crate::shared::{RELAXED, Shared};

    /// A `Shared` primed as "playing, mid-track, past the first block" — the
    /// only state in which a short drain is a genuine dropout.
    fn playing() -> Shared {
        let s = Shared::new(8_000, 2);
        s.active.store(true, RELAXED);
        s.decode_done.store(false, RELAXED);
        s.played_frames.store(1, RELAXED);
        s.set_master_gain(1.0);
        s.set_master_ramp(1.0, 0);
        s
    }

    // Validating the instrument before trusting its silence: feed it a starve
    // that is definitely present and check that it registers.
    #[test]
    fn an_empty_ring_registers_as_an_underrun() {
        let s = playing();
        let mut data = [1.0f32; 8]; // 4 stereo frames the ring cannot supply
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        assert_eq!(s.underruns.load(RELAXED), 1);
        assert_eq!(s.underrun_frames.load(RELAXED), 4);
        assert_eq!(data, [0.0; 8], "a starved callback must emit silence");
    }

    #[test]
    fn a_partial_drain_counts_only_the_missing_frames() {
        let s = playing();
        s.buffer.push(&[0.5; 4]); // 2 of the 4 requested frames
        let mut data = [0.0f32; 8];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        assert_eq!(s.underruns.load(RELAXED), 1);
        assert_eq!(s.underrun_frames.load(RELAXED), 2);
        assert_eq!(&data[..4], &[0.5; 4], "the frames that arrived still play");
        assert_eq!(&data[4..], &[0.0; 4], "the missing ones are silence");
    }

    #[test]
    fn a_fed_ring_reports_no_underrun() {
        let s = playing();
        s.buffer.push(&[0.25; 8]);
        let mut data = [0.0f32; 8];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        assert_eq!(s.underruns.load(RELAXED), 0);
        assert_eq!(s.underrun_frames.load(RELAXED), 0);
    }

    #[test]
    fn the_drained_tail_of_the_last_track_is_not_an_underrun() {
        let s = playing();
        s.decode_done.store(true, RELAXED); // decoded to EOF, nothing queued
        let mut data = [0.0f32; 8];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        assert_eq!(s.underruns.load(RELAXED), 0);
    }

    #[test]
    fn the_starve_before_the_first_block_is_not_an_underrun() {
        let s = playing();
        s.played_frames.store(0, RELAXED); // Play sent, controller not there yet
        let mut data = [0.0f32; 8];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        assert_eq!(s.underruns.load(RELAXED), 0);
    }

    // The guard's job is invisible when it works, so the tests check the
    // counters against material that is definitely too hot rather than trusting
    // a quiet log.
    #[test]
    fn an_over_full_scale_signal_is_clamped_and_counted() {
        let s = playing();
        s.buffer.push(&[2.0, -3.0, 0.5, -0.5]); // 2 stereo frames, first too hot
        let mut data = [0.0f32; 4];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        assert_eq!(data, [1.0, -1.0, 0.5, -0.5]);
        assert_eq!(
            s.clipped_frames.load(RELAXED),
            1,
            "one frame, not one sample"
        );
        assert_eq!(s.clip_peak(), 3.0, "the peak is the worst sample seen");
    }

    #[test]
    fn a_signal_within_full_scale_is_untouched() {
        let s = playing();
        s.buffer.push(&[1.0, -1.0, 0.25, -0.25]);
        let mut data = [0.0f32; 4];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        assert_eq!(data, [1.0, -1.0, 0.25, -0.25]);
        assert_eq!(s.clipped_frames.load(RELAXED), 0);
    }

    #[test]
    fn the_guard_can_be_switched_off() {
        let s = playing();
        s.clip_guard.store(false, RELAXED);
        s.buffer.push(&[2.0, -3.0]);
        let mut data = [0.0f32; 2];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        assert_eq!(data, [2.0, -3.0], "off means the samples pass through");
        assert_eq!(s.clipped_frames.load(RELAXED), 0);
    }

    #[test]
    fn the_visualizer_tap_sees_the_clamped_signal() {
        let s = playing();
        s.buffer.push(&[4.0, -4.0]);
        let mut data = [0.0f32; 2];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        let (mut l, mut r) = (Vec::new(), Vec::new());
        s.viz.latest_stereo(1, &mut l, &mut r);
        assert_eq!(
            (l[0], r[0]),
            (1.0, -1.0),
            "the tap must not exceed the window"
        );
    }

    // The integer path only runs when a device negotiates I16/U16 — PipeWire
    // here negotiates F32 — so the conversion is exercised directly rather than
    // through a device that may never ask for it.
    #[test]
    fn integer_output_rounds_to_nearest_instead_of_toward_zero() {
        let v = 100.6 / 32_768.0;
        assert_eq!(i16::from_f32(v), 101);
        assert_eq!(i16::from_f32(-v), -101);
        // What the cast in `dasp` does with the same sample, both signs biased
        // toward silence — the half-LSB this replaces.
        assert_eq!((v * 32_768.0) as i16, 100);
        assert_eq!((-v * 32_768.0) as i16, -100);
    }

    #[test]
    fn integer_output_saturates_at_full_scale() {
        assert_eq!(i16::from_f32(1.0), i16::MAX);
        assert_eq!(i16::from_f32(-1.0), i16::MIN);
        // Past full scale: with the clip guard off, nothing upstream bounds it.
        assert_eq!(i16::from_f32(47.8), i16::MAX);
        assert_eq!(i16::from_f32(-47.8), i16::MIN);
        // u16 is the same value at unsigned mid-scale.
        assert_eq!(u16::from_f32(0.0), 32_768);
        assert_eq!(u16::from_f32(1.0), u16::MAX);
        assert_eq!(u16::from_f32(-1.0), u16::MIN);
    }

    #[test]
    fn a_paused_stream_is_not_an_underrun() {
        let s = playing();
        s.active.store(false, RELAXED);
        let mut data = [1.0f32; 8];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging);
        assert_eq!(s.underruns.load(RELAXED), 0);
        assert_eq!(data, [0.0; 8], "a paused stream still emits silence");
    }
}
