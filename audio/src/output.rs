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

/// How far past its period the gap between two callbacks must run before the
/// later one counts as late.
///
/// Not a guess: it is the device's buffer depth. cpal's ALSA backend starts
/// playback once two periods are filled and keeps it there, and the lead this
/// stage measures alongside (see [`note_callback`]) reads 23.7 ms against an
/// 11.6 ms period on PipeWire here — two periods of audio queued ahead of the
/// write point. So two periods of wall clock with no callback is exactly the
/// point at which the device has nothing left to play.
///
/// A tighter test would report nothing useful anyway: gaps jitter either side
/// of the period on a perfectly healthy stream — they average to it, and this
/// machine's idle worst case is 1.86 periods with no underrun behind it.
const LATE_FACTOR: u32 = 2;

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
    /// The device actually open, as its id (`None` = system default).
    active: Option<String>,
    /// The hardware description of that device, for the UI. Read off the open
    /// device rather than looked up, so it costs nothing and is right even for
    /// a device the picker is not currently listing.
    active_hardware: Option<String>,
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

/// Sample formats this stage can hand a device, in the order it prefers them.
///
/// `f32` first: it is what the mixer already produces, so nothing is quantized
/// on the way out at all. Then deepest integer first — on a device opened
/// directly, 32 and 24 bits both carry the mixer's full precision, while 16
/// does not and has to be dithered for it. The two 16-bit formats are the
/// fallback, not the target.
///
/// Kept in step with the match in [`start_stream`]: a format listed here and
/// not built there would be chosen and then fail to open.
const PREFERRED: [cpal::SampleFormat; 5] = [
    cpal::SampleFormat::F32,
    cpal::SampleFormat::I32,
    cpal::SampleFormat::I24,
    cpal::SampleFormat::I16,
    cpal::SampleFormat::U16,
];

/// One output the picker can offer.
///
/// The `id` selects it and is what the config stores. Two spellings, told apart
/// by [`SINK_PREFIX`]: a sound server's sink (`sink:alsa_output.usb-…`), or the
/// cpal host's own device identity — on ALSA a PCM name (`alsa:hw:CARD=2,DEV=0`),
/// on WASAPI the endpoint id, on CoreAudio the device uid. The `description` is
/// the human name, and is the only thing the picker shows.
#[derive(Debug, Clone)]
pub struct OutputDevice {
    pub id: String,
    pub description: String,
}

/// The prefix marking an id as a sound-server sink rather than an ALSA PCM.
/// The rest of the id is the server's own sink name, which is stable across
/// reboots and replugs — safe to keep in the config.
pub(crate) const SINK_PREFIX: &str = "sink:";

/// How long one enumeration is reused. On Linux it costs a round trip to the
/// sound server, and cycling the OUTPUT row asks for the list on every click.
/// Short enough that a DAC plugged in mid-session turns up on the next pass.
const DEVICE_LIST_TTL: Duration = Duration::from_secs(5);

/// `(taken at, the `exclusive` it was taken for, the list)`.
static DEVICE_LIST: std::sync::Mutex<Option<(Instant, bool, Vec<OutputDevice>)>> =
    std::sync::Mutex::new(None);

/// The available output devices, for the picker.
///
/// `exclusive` adds the raw ALSA card PCMs on Linux — direct, bit-perfect
/// access to the hardware, bypassing the sound server. They are off by default
/// because they are not what a player normally wants: taking the card exclusively
/// stops every other application's audio, and while the server holds it they
/// cannot be opened at all. On Windows and macOS it does nothing; those hosts
/// already enumerate the real devices.
pub(crate) fn output_devices(exclusive: bool) -> Vec<OutputDevice> {
    let mut cache = DEVICE_LIST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, was, list)) = cache.as_ref()
        && *was == exclusive
        && at.elapsed() < DEVICE_LIST_TTL
    {
        return list.clone();
    }
    let list = enumerate_output_devices(exclusive);
    *cache = Some((Instant::now(), exclusive, list.clone()));
    list
}

/// Drop the cached enumeration, so the next call asks the system again.
/// Called when the picker is about to be walked after something changed.
pub(crate) fn forget_output_devices() {
    *DEVICE_LIST.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The enumeration itself, behind the cache above.
///
/// On Linux the list is the sound server's sinks — the outputs pavucontrol
/// shows — because cpal has no PipeWire or PulseAudio host and its ALSA one
/// reports alsa-lib's PCM configuration instead. See [`crate::sinks`] for what
/// that difference costs: 52 entries against the one device that exists.
///
/// Windows and macOS need none of this. cpal's WASAPI host enumerates
/// `EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE)` — the active endpoints, the
/// same list as the system sound panel — and its CoreAudio host enumerates
/// `kAudioHardwarePropertyDevices`. Both are already the machine's real
/// outputs, so both are passed through untouched.
fn enumerate_output_devices(exclusive: bool) -> Vec<OutputDevice> {
    #[cfg(target_os = "linux")]
    {
        if let Some(sinks) = crate::sinks::sinks() {
            let mut out: Vec<OutputDevice> = sinks
                .into_iter()
                .map(|s| OutputDevice {
                    id: format!("{SINK_PREFIX}{}", s.name),
                    description: s.description,
                })
                .collect();
            if exclusive {
                out.extend(cpal_devices().into_iter().filter(|d| is_raw_card(&d.id)));
            }
            return out;
        }
        // No server. Every ALSA PCM now *is* direct hardware access, so the
        // question `exclusive` asks does not arise — but the plugin stubs
        // still have to go, or the list is unusable for the same reason.
        tracing::info!("no sound server; offering ALSA cards directly");
        cpal_devices()
            .into_iter()
            .filter(|d| is_card_pcm(&d.id))
            .collect()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = exclusive;
        cpal_devices()
    }
}

/// Whether an ALSA PCM id addresses a real card, rather than one of alsa-lib's
/// conversion or routing plugins (`null`, `lavrate`, `speex`, `upmix`, `oss`, …).
/// Used only for the no-sound-server fallback.
#[cfg(target_os = "linux")]
fn is_card_pcm(id: &str) -> bool {
    let pcm = id.split_once(':').map_or(id, |(_, rest)| rest);
    pcm.contains("CARD=") || pcm.starts_with("hw:") || pcm.starts_with("plughw:")
}

/// Whether an ALSA PCM id is *direct* hardware access — what exclusive mode
/// offers. Narrower than [`is_card_pcm`]: `sysdefault:`/`front:`/`surround*:`
/// all reach a card, but through alsa-lib's conversion layer, which is exactly
/// what someone asking for bit-perfect output is trying to avoid.
#[cfg(target_os = "linux")]
fn is_raw_card(id: &str) -> bool {
    let pcm = id.split_once(':').map_or(id, |(_, rest)| rest);
    pcm.starts_with("hw:") || pcm.starts_with("plughw:")
}

/// Every device cpal's host reports, as `(id, description)`.
///
/// Nothing is opened here, so it is cheap and quiet — probing every PCM cost
/// ~33 ms and made ALSA write its own complaints to stderr.
fn cpal_devices() -> Vec<OutputDevice> {
    let host = cpal::default_host();
    let devs = match host.output_devices() {
        Ok(devs) => devs,
        Err(e) => {
            tracing::warn!(error = %e, "could not enumerate output devices");
            return Vec::new();
        }
    };
    devs.filter_map(|d| {
        let (Some(id), Ok(desc)) = (device_id(&d), d.description()) else {
            return None;
        };
        Some(OutputDevice {
            id,
            description: desc.name().to_string(),
        })
    })
    .collect()
}

/// Pick a stream config this stage can actually build.
///
/// The device's own default wins whenever we can use it and no particular rate
/// was asked for — it is what the sound server has already negotiated with
/// everything else. Taking *only* that,
/// though, rejected devices that were ready to speak a format we handle: every
/// HDA output on this machine (all three HDMIs, the S/PDIF, the second analog
/// path) reports I32 as its default and I16 as an alternative, and giving up on
/// the default cost 5 of the 22 devices in the picker — every one of which
/// takes I16, which this stage has always been able to write.
///
/// So when the default is unusable, the rate and channel count of that default
/// are held and only the sample format moves. Returns the config together with
/// the default format it had to leave behind, for the caller to log.
fn choose_config(
    device: &cpal::Device,
    want_rate: Option<u32>,
) -> Result<(cpal::SupportedStreamConfig, Option<cpal::SampleFormat>), AudioError> {
    let default = device.default_output_config()?;
    // `want_rate` is the file's own rate, when the player is following it.
    // Without one, the device's default rate is the target, as it always was.
    let rate = want_rate.unwrap_or(default.sample_rate());
    if PREFERRED.contains(&default.sample_format()) && default.sample_rate() == rate {
        return Ok((default, None));
    }
    let picked = pick_supported(device.supported_output_configs()?, rate, default.channels())
        .ok_or(AudioError::UnsupportedFormat(default.sample_format()))?;
    // Only report a format substitution; a rate the caller asked for is not a
    // surprise to it.
    let rejected =
        (picked.sample_format() != default.sample_format()).then_some(default.sample_format());
    Ok((picked, rejected))
}
/// The choice itself, over what the device reported. Separate from
/// [`choose_config`] because a `cpal::Device` cannot be conjured in a test and
/// a list of ranges can.
///
/// Ranked by how far each candidate moves from the rate and channel count
/// asked for: channel count first (the one difference the rest of the engine is
/// built around), then the sample rate, then the format preference.
///
/// Rate before format, because the rate is the more expensive thing to be wrong
/// about: a format we did not prefer costs one conversion in the callback, a
/// rate we could have hit costs a resample of every sample in the file — and
/// when the caller asked for a specific rate, not resampling is the whole
/// point of asking. Where the rate cannot be met exactly, the nearest one wins,
/// so a miss costs as little resampling as the device allows.
fn pick_supported(
    ranges: impl Iterator<Item = cpal::SupportedStreamConfigRange>,
    rate: cpal::SampleRate,
    channels: cpal::ChannelCount,
) -> Option<cpal::SupportedStreamConfig> {
    ranges
        .filter_map(|range| {
            let format = PREFERRED.iter().position(|f| *f == range.sample_format())?;
            let got = rate.clamp(range.min_sample_rate(), range.max_sample_rate());
            // Distance, not a yes/no: a device that cannot do 88.2 kHz should
            // answer with the nearest rate it has, and measured here one HDMI
            // output answered 32 kHz because every miss ranked alike and the
            // first format match won.
            let rank = (range.channels() != channels, got.abs_diff(rate), format);
            Some((rank, range.with_sample_rate(got)))
        })
        .min_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, cfg)| cfg)
}

/// The human description of a device's hardware. Free: cpal reads it from the
/// enumeration, without opening anything.
fn describe(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_string())
}

/// cpal's stable identity for a device, as the string the config stores.
fn device_id(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|id| id.to_string())
}

/// A resolved output: the cpal device to open, plus how to name it afterwards.
struct Resolved {
    device: cpal::Device,
    /// The id actually resolved (`None` = system default). Answered back so a
    /// config holding an older spelling is migrated the first time it opens.
    id: Option<String>,
    /// The human name for the UI. Carried rather than read off the device,
    /// because for a sink the cpal device is the sound server's own PCM and
    /// would describe itself as "PulseAudio Sound Server" — true, and useless
    /// next to a picker that just offered "Composite USB-Device Analog Stereo".
    description: Option<String>,
}

/// Point the sound-server PCM at one specific sink.
///
/// `PULSE_SINK` is read by alsa-lib's pulse plugin when the PCM is opened, and
/// is the only way through: cpal resolves devices out of its own enumeration,
/// so a PCM name carrying the sink inline (`pulse:DEVICE=…`) cannot be handed
/// to it. Verified here 2026-09-11 by aiming a tone at a temporary null sink
/// and reading the routing back out of the server — the stream landed on the
/// sink asked for, not on the default.
///
/// # Safety
/// `set_var` is unsound only against a concurrent `getenv` in another thread.
/// This runs on the UI thread inside engine construction, before that engine's
/// decoder and device threads exist, and nothing else in the player touches the
/// environment.
#[cfg(target_os = "linux")]
fn aim_at_sink(sink: Option<&str>) {
    // SAFETY: as above — the UI thread, inside engine construction, before this
    // engine's decoder and device threads exist; nothing else reads the
    // environment.
    unsafe {
        match sink {
            Some(name) => std::env::set_var("PULSE_SINK", name),
            // Cleared, not left behind: switching from a sink back to the
            // system default has to actually follow the default again.
            None => std::env::remove_var("PULSE_SINK"),
        }
    }
}

/// Resolve the output device to open: `want` by id, else the system default.
fn resolve_device(want: Option<&str>) -> Result<Resolved, AudioError> {
    let host = cpal::default_host();

    // A sound-server sink: open the server's own PCM, aimed at that sink.
    #[cfg(target_os = "linux")]
    if let Some(sink) = want.and_then(|w| w.strip_prefix(SINK_PREFIX)) {
        aim_at_sink(Some(sink));
        // `pulse` is alsa-lib's plugin for the server; `default` is whatever
        // the machine points at, which on a PipeWire or PulseAudio box is the
        // same server. Either honours PULSE_SINK.
        let server = ["alsa:pulse", "alsa:default"]
            .iter()
            .find_map(|id| id.parse::<cpal::DeviceId>().ok())
            .and_then(|id| host.device_by_id(&id));
        if let Some(device) = server {
            let description = crate::sinks::sinks()
                .into_iter()
                .flatten()
                .find(|s| s.name == sink)
                .map(|s| s.description);
            return Ok(Resolved {
                device,
                id: Some(want.unwrap_or_default().to_string()),
                description,
            });
        }
        tracing::warn!(sink, "no sound-server PCM to reach this sink through");
    }
    #[cfg(target_os = "linux")]
    aim_at_sink(None);

    if let Some(want) = want {
        // cpal's own stable identity, `host:device` — on ALSA the PCM name,
        // e.g. `alsa:hw:CARD=2,DEV=0`. This is what the config stores.
        let found = want
            .parse::<cpal::DeviceId>()
            .ok()
            .and_then(|id| host.device_by_id(&id))
            // A config written before devices were keyed on the id holds a
            // description instead. Resolve that the old way — first match, as
            // it always was — so the setting survives the change.
            .or_else(|| {
                host.output_devices().ok().and_then(|mut ds| {
                    ds.find(|d| {
                        d.description()
                            .ok()
                            .map(|desc| desc.name().to_string())
                            .as_deref()
                            == Some(want)
                    })
                })
            });
        if let Some(d) = found {
            // Answer with the id however it was found, so a description in the
            // config is migrated the first time the device is opened.
            let id = device_id(&d).unwrap_or_else(|| want.to_string());
            let description = describe(&d);
            return Ok(Resolved {
                device: d,
                id: Some(id),
                description,
            });
        }
        tracing::warn!(
            device = want,
            "requested output device not found; using default"
        );
    }
    let device = host
        .default_output_device()
        .ok_or(AudioError::NoOutputDevice)?;
    let description = describe(&device);
    Ok(Resolved {
        device,
        id: None,
        description,
    })
}

impl Output {
    /// Open an output device, size a [`Shared`] to its rate/channels, and start
    /// the (idle) output stream. `want` selects a device by name; `None` (or an
    /// unknown name) uses the system default. Returns the stage handle, the
    /// shared state, and the name actually opened (`None` = system default).
    pub(crate) fn open(
        want: Option<&str>,
        want_rate: Option<u32>,
    ) -> Result<(Self, Arc<Shared>, Option<String>), AudioError> {
        let Resolved {
            device,
            id: active,
            description: hardware,
        } = resolve_device(want)?;
        let (supported, rejected) = choose_config(&device, want_rate)?;
        if let Some(f) = rejected {
            tracing::info!(
                device_default = ?f,
                using = ?supported.sample_format(),
                "device's default sample format is not one this stage can convert to"
            );
        }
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
                active_hardware: hardware,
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

    /// The hardware behind the open device, for the UI.
    pub(crate) fn active_hardware(&self) -> Option<&str> {
        self.active_hardware.as_deref()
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
        let Resolved {
            device,
            id: active,
            description,
        } = resolve_device(self.want.as_deref())?;
        // Same choice as the first open, so a device that needed a format other
        // than its default comes back on that same format rather than failing.
        // At the rate this engine was built around: `Shared` is sized for it
        // and the decoder thread captured it, so a recovery has to come back on
        // the same rate or not at all.
        let (supported, _) = choose_config(&device, Some(self.shared.out_rate))?;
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
        self.active_hardware = description;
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
    // These arms are what [`PREFERRED`] lists; adding one means adding it there
    // too, or the format will never be chosen.
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => build_stream::<f32>(device, &config, shared, failed),
        cpal::SampleFormat::I32 => build_stream::<i32>(device, &config, shared, failed),
        cpal::SampleFormat::I24 => build_stream::<cpal::I24>(device, &config, shared, failed),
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
    /// One quantization step in the mixer's `f32` units — the amplitude the
    /// dither spans — or `0.0` where dithering this format is pointless, which
    /// is what switches it off.
    ///
    /// Zero for `f32` (nothing is quantized) and for the 24- and 32-bit integer
    /// formats: their steps sit at -139 and -192 dBFS, below the mixer's own
    /// `f32` precision and far below the noise floor of anything that reaches
    /// it, so dither there would add hiss without removing an error worth
    /// removing.
    const DITHER_LSB: f32;
    fn from_f32(v: f32) -> Self;
}

impl OutSample for f32 {
    const DITHER_LSB: f32 = 0.0;
    fn from_f32(v: f32) -> Self {
        v
    }
}

impl OutSample for i16 {
    const DITHER_LSB: f32 = 1.0 / 32_768.0;
    fn from_f32(v: f32) -> Self {
        (v * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16
    }
}

impl OutSample for u16 {
    const DITHER_LSB: f32 = <i16 as OutSample>::DITHER_LSB;
    fn from_f32(v: f32) -> Self {
        // Same value, shifted to unsigned mid-scale.
        (i32::from(i16::from_f32(v)) + 32_768) as u16
    }
}

/// The deeper integer formats, for a device opened directly.
///
/// Both scale and round the same way [`i16`] does, in `f64` — `f32` cannot hold
/// 2^31 - 1, so the clamp bound alone would be wrong at full scale. The cast
/// saturates, as everywhere else here.
impl OutSample for i32 {
    const DITHER_LSB: f32 = 0.0;
    fn from_f32(v: f32) -> Self {
        (f64::from(v) * 2_147_483_648.0).round() as i32
    }
}

impl OutSample for cpal::I24 {
    const DITHER_LSB: f32 = 0.0;
    fn from_f32(v: f32) -> Self {
        // `I24` is stored in an `i32` and must hold a 24-bit value, so this
        // clamps rather than leaning on the saturating cast.
        let q = (f64::from(v) * 8_388_608.0).round();
        cpal::I24::new_unchecked(q.clamp(-8_388_608.0, 8_388_607.0) as i32)
    }
}

/// TPDF dither for the integer output path: one triangular value per sample,
/// spanning ±1 LSB, added immediately before the rounding in [`OutSample`].
///
/// Rounding alone leaves an error that is a *function of* the signal, not noise:
/// on a quiet passage it becomes harmonic distortion, and below half an LSB the
/// signal quantizes to a flat zero and simply disappears. A triangular random
/// value makes that error independent of the signal — distortion becomes a
/// steady, tuneless hiss, and detail below the LSB survives as a modulation of
/// it. The cost is real and is the reason this is a preference: total noise
/// rises 4.77 dB (error power q²/12 → q²/4), from -95.3 dBFS to -90.5 dBFS at
/// 16 bits.
///
/// Triangular rather than one uniform value (RPDF): RPDF already decorrelates
/// the error, but leaves its *power* varying with the signal, so the noise floor
/// audibly breathes under a fade. TPDF is the cheapest distribution that fixes
/// both, and it is what every mastering chain uses.
///
/// Two xorshift32 streams, differenced: each is uniform over [0, 1), so the
/// difference is triangular over (-1, 1) with zero mean and no extra constant.
/// Seeds are fixed, not clock-derived — the noise is inaudible either way and a
/// reproducible sequence is what lets [`crate::dither_response`] measure it.
struct Tpdf {
    a: u32,
    b: u32,
}

impl Tpdf {
    const fn new() -> Self {
        // Any non-zero pair; xorshift32 is dead at zero.
        Self {
            a: 0x2545_f491,
            b: 0x9e37_79b9,
        }
    }

    /// One triangular sample over (-1, 1).
    fn next(&mut self) -> f32 {
        Self::uniform(&mut self.a) - Self::uniform(&mut self.b)
    }

    /// xorshift32, mapped to [0, 1) from the top 24 bits — the ones an `f32`
    /// can hold exactly, and the ones this generator has the best of.
    fn uniform(s: &mut u32) -> f32 {
        *s ^= *s << 13;
        *s ^= *s >> 17;
        *s ^= *s << 5;
        (*s >> 8) as f32 * (1.0 / 16_777_216.0)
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
    // Dither state, per stream: a fresh sequence after a device recovery is as
    // good as a continued one, and keeping it out of `Shared` keeps it off the
    // atomics the realtime thread already touches.
    let mut dither = Tpdf::new();
    // Late-callback instrument state: when the previous callback started and
    // how many frames it delivered. Per stream, so a recovery starts a fresh
    // measurement instead of counting the reopen gap as a missed deadline.
    let mut prev: Option<(Instant, usize)> = None;
    device.build_output_stream(
        config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let entry = Instant::now();
            let frames = data.len() / channels;
            let ts = info.timestamp();
            note_callback(
                &shared,
                prev,
                entry,
                ts.playback.duration_since(&ts.callback),
            );
            fill(data, &shared, channels, &mut staging, &mut dither);
            shared
                .callback_work_peak_us
                .fetch_max(entry.elapsed().as_micros() as u64, RELAXED);
            prev = Some((entry, frames));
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

/// The late-callback instrument, run at the top of every output callback.
///
/// The underrun counters cannot see this fault: they report a ring that came up
/// short, and a callback that is not running reports nothing at all. So the
/// callback times itself. `prev` is the previous callback's entry time and the
/// frames it handed the device — that is exactly how long the wall clock had to
/// elapse before the device ran dry — and `entry` is now.
///
/// `lead` is what the device says it still has queued: `playback - callback`
/// from the stream timestamps, which cpal's ALSA backend derives from
/// `snd_pcm_status_get_delay()`. It sets the scale the gap is judged against —
/// the audio that has to run out before a late callback costs anything.
///
/// It does *not* see a late callback, which is worth knowing before reading it
/// as if it did: measured against a deliberate 1.2-second stop of the process,
/// the minimum lead stayed at a healthy 23.7 ms, because ALSA takes the xrun
/// and re-prepares the stream before the next callback is entered. By the time
/// we are asked for audio again the damage is done and the delay has reset. The
/// gap is the instrument that registers the fault; the lead calibrates it.
///
/// Atomics only, like the rest of this thread: the controller turns these into
/// log lines.
fn note_callback(
    shared: &Shared,
    prev: Option<(Instant, usize)>,
    entry: Instant,
    lead: Option<Duration>,
) {
    shared.callbacks.fetch_add(1, RELAXED);
    if let Some(lead) = lead {
        shared
            .callback_lead_min_us
            .fetch_min(lead.as_micros() as u64, RELAXED);
    }
    let Some((prev_entry, prev_frames)) = prev else {
        return; // first callback of this stream: nothing to measure against
    };
    if prev_frames == 0 {
        return;
    }
    let period = Duration::from_micros(prev_frames as u64 * 1_000_000 / shared.out_rate as u64);
    let gap = entry.duration_since(prev_entry);
    shared
        .callback_period_us
        .store(period.as_micros() as u64, RELAXED);
    shared
        .callback_gap_peak_us
        .fetch_max(gap.as_micros() as u64, RELAXED);
    if gap > period * LATE_FACTOR {
        shared.late_callbacks.fetch_add(1, RELAXED);
    }
}

/// Output callback: emit gain-scaled samples while playing, else silence.
fn fill<T: OutSample>(
    data: &mut [T],
    shared: &Shared,
    channels: usize,
    staging: &mut Vec<f32>,
    dither: &mut Tpdf,
) {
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
        // Dither: read once per callback like the guard, and only where there
        // is a quantizer worth dithering — `DITHER_LSB` is zero on a float
        // device and on the 24/32-bit ones, so this is a compile-time false on
        // those streams and the branch below folds away with it.
        let dithering = T::DITHER_LSB > 0.0 && shared.dither.load(RELAXED);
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
                // Dither last, after the guard: it is the quantizer's input
                // that has to be randomized, and ±1 LSB past full scale is
                // what `from_f32` saturates for.
                data[base + c] = T::from_f32(if dithering {
                    v + dither.next() * T::DITHER_LSB
                } else {
                    v
                });
                // Tap left/right for the stereo visualizer; mono output (1ch)
                // feeds both channels the same value. Post-clamp and
                // pre-dither — the tap shows the signal, not the LSB of hiss
                // sitting under it.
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
    use super::{LATE_FACTOR, OutSample, Tpdf, fill, note_callback, pick_supported};
    use crate::shared::{RELAXED, Shared};
    use std::time::{Duration, Instant};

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
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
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
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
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
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
        assert_eq!(s.underruns.load(RELAXED), 0);
        assert_eq!(s.underrun_frames.load(RELAXED), 0);
    }

    #[test]
    fn the_drained_tail_of_the_last_track_is_not_an_underrun() {
        let s = playing();
        s.decode_done.store(true, RELAXED); // decoded to EOF, nothing queued
        let mut data = [0.0f32; 8];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
        assert_eq!(s.underruns.load(RELAXED), 0);
    }

    #[test]
    fn the_starve_before_the_first_block_is_not_an_underrun() {
        let s = playing();
        s.played_frames.store(0, RELAXED); // Play sent, controller not there yet
        let mut data = [0.0f32; 8];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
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
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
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
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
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
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
        assert_eq!(data, [2.0, -3.0], "off means the samples pass through");
        assert_eq!(s.clipped_frames.load(RELAXED), 0);
    }

    #[test]
    fn the_visualizer_tap_sees_the_clamped_signal() {
        let s = playing();
        s.buffer.push(&[4.0, -4.0]);
        let mut data = [0.0f32; 2];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
        let (mut l, mut r) = (Vec::new(), Vec::new());
        s.viz.latest_stereo(1, &mut l, &mut r);
        assert_eq!(
            (l[0], r[0]),
            (1.0, -1.0),
            "the tap must not exceed the window"
        );
    }

    // --- Choosing a stream config ---
    //
    // The case these come from is real and was measured, not imagined: on this
    // machine all three HDMI outputs, the S/PDIF and the second analog path
    // report I32 as their default and I16 as an alternative, and taking the
    // default alone rejected all five.

    /// One entry as a device reports it.
    fn range(
        format: cpal::SampleFormat,
        channels: u16,
        rates: std::ops::RangeInclusive<u32>,
    ) -> cpal::SupportedStreamConfigRange {
        cpal::SupportedStreamConfigRange::new(
            channels,
            *rates.start(),
            *rates.end(),
            cpal::SupportedBufferSize::Unknown,
            format,
        )
    }

    #[test]
    fn a_hardware_device_opens_at_its_deepest_format() {
        use cpal::SampleFormat::{I16, I32};
        // Exactly what `hw:CARD=0,DEV=7` ("HDA NVidia, HDMI 1") reports. Both
        // are writable; 32 bits carries the mixer's precision and 16 does not.
        let got = pick_supported(
            [
                range(I16, 2, 44_100..=192_000),
                range(I32, 2, 44_100..=192_000),
            ]
            .into_iter(),
            44_100,
            2,
        )
        .expect("a device offering I16 and I32 must not be rejected");
        assert_eq!(got.sample_format(), I32);
        assert_eq!(got.sample_rate(), 44_100, "the device's own rate is held");
        assert_eq!(got.channels(), 2);
    }

    #[test]
    fn sixteen_bits_is_the_fallback_not_the_target() {
        use cpal::SampleFormat::{I16, I24};
        let got = pick_supported(
            [
                range(I16, 2, 48_000..=48_000),
                range(I24, 2, 48_000..=48_000),
            ]
            .into_iter(),
            48_000,
            2,
        )
        .unwrap();
        assert_eq!(got.sample_format(), I24);
        // And with nothing deeper on offer, 16 bits is taken and dithered.
        let got = pick_supported([range(I16, 2, 48_000..=48_000)].into_iter(), 48_000, 2).unwrap();
        assert_eq!(got.sample_format(), I16);
        // That 16 bits is the one format dithered is asserted where it can be
        // seen rather than asserted about a constant: `dither_response`'s
        // `the_deep_formats_are_never_dithered`.
    }

    #[test]
    fn a_float_format_is_preferred_over_an_integer_one() {
        use cpal::SampleFormat::{F32, I16, I32};
        let got = pick_supported(
            [
                range(I16, 2, 48_000..=48_000),
                range(I32, 2, 48_000..=48_000),
                range(F32, 2, 48_000..=48_000),
            ]
            .into_iter(),
            48_000,
            2,
        )
        .unwrap();
        assert_eq!(
            got.sample_format(),
            F32,
            "nothing should be quantized if it need not be"
        );
    }

    #[test]
    fn the_channel_count_outranks_the_format_preference() {
        use cpal::SampleFormat::{F32, I16};
        // Moving to 8 channels would resize everything downstream of the mixer;
        // moving to I16 costs one conversion. The cheaper change wins.
        let got = pick_supported(
            [
                range(F32, 8, 48_000..=48_000),
                range(I16, 2, 48_000..=48_000),
            ]
            .into_iter(),
            48_000,
            2,
        )
        .unwrap();
        assert_eq!((got.sample_format(), got.channels()), (I16, 2));
    }

    #[test]
    fn a_rate_the_device_cannot_reach_is_clamped_into_range() {
        use cpal::SampleFormat::I16;
        let got = pick_supported([range(I16, 2, 48_000..=96_000)].into_iter(), 44_100, 2).unwrap();
        assert_eq!(got.sample_rate(), 48_000);
    }

    #[test]
    fn a_rate_that_cannot_be_met_lands_on_the_nearest_one() {
        use cpal::SampleFormat::I32;
        // The shape "HDA NVidia, HDMI 1" reports: several disjoint ranges, one
        // of them far below. Asking for 88.2 kHz must not land on 32 kHz
        // because that range came first.
        let ranges = || {
            [
                range(I32, 2, 32_000..=32_000),
                range(I32, 2, 44_100..=48_000),
                range(I32, 2, 96_000..=192_000),
            ]
            .into_iter()
        };
        assert_eq!(
            pick_supported(ranges(), 88_200, 2).unwrap().sample_rate(),
            96_000
        );
        assert_eq!(
            pick_supported(ranges(), 44_100, 2).unwrap().sample_rate(),
            44_100
        );
        assert_eq!(
            pick_supported(ranges(), 8_000, 2).unwrap().sample_rate(),
            32_000
        );
    }

    #[test]
    fn the_rate_outranks_the_format_preference() {
        use cpal::SampleFormat::{F32, I32};
        // A 44.1 kHz file against a device that can only float at 48 kHz.
        // Taking the float would resample every sample of it — which is the
        // one thing asking for the rate was meant to avoid.
        let got = pick_supported(
            [
                range(F32, 2, 48_000..=48_000),
                range(I32, 2, 44_100..=192_000),
            ]
            .into_iter(),
            44_100,
            2,
        )
        .unwrap();
        assert_eq!(
            (got.sample_format(), got.sample_rate()),
            (I32, 44_100),
            "the rate asked for must survive the format preference"
        );
    }

    #[test]
    fn the_source_rate_is_taken_where_the_device_reaches_it() {
        use cpal::SampleFormat::I32;
        // One `hw:` range, the shape a real card reports: any of these rates.
        for want in [44_100u32, 48_000, 96_000, 192_000] {
            let got =
                pick_supported([range(I32, 2, 44_100..=192_000)].into_iter(), want, 2).unwrap();
            assert_eq!(got.sample_rate(), want);
        }
    }

    #[test]
    fn a_device_offering_nothing_we_can_convert_to_is_rejected() {
        use cpal::SampleFormat::{DsdU8, F64, I8, U8};
        assert!(
            pick_supported(
                [
                    range(I8, 2, 48_000..=48_000),
                    range(U8, 2, 48_000..=48_000),
                    range(F64, 2, 48_000..=48_000),
                    range(DsdU8, 2, 48_000..=48_000),
                ]
                .into_iter(),
                48_000,
                2,
            )
            .is_none(),
            "picking a format the output stage cannot build would fail later, louder"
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

    /// What this host offers and what the output stage makes of it — the report
    /// the numbers on [`output_devices`] and [`choose_config`] came from,
    /// and the way to re-read them on another machine:
    ///
    /// ```text
    /// cargo test --release -p audio -- --ignored --nocapture output_devices
    /// ```
    ///
    /// Printed, not asserted: the answer belongs to whatever hardware is
    /// plugged in. It also times the enumeration, which is not free — every row
    /// is an ALSA open — and runs on a click of the OUTPUT row in the settings
    /// panel.
    #[test]
    #[ignore = "measurement report, printed rather than asserted"]
    fn output_devices() {
        use cpal::traits::{DeviceTrait, HostTrait};

        let host = cpal::default_host();
        let mut enumerated = 0usize;
        println!("\n=== output devices, as this stage resolves them ===");
        println!(
            "{:<32}{:<32}{:>9}{:>13}",
            "id", "hardware", "default", "opened"
        );
        for d in host.output_devices().unwrap() {
            let (Some(id), Ok(desc)) = (super::device_id(&d), d.description()) else {
                continue;
            };
            enumerated += 1;
            let name = desc.name().to_string();
            let (default, opened) = match super::choose_config(&d, None) {
                Ok((cfg, Some(was))) => (format!("{was:?}"), format!("{:?}", cfg.sample_format())),
                Ok((cfg, None)) => {
                    let f = format!("{:?}", cfg.sample_format());
                    (f.clone(), f)
                }
                Err(_) => ("-".to_string(), "not offered".to_string()),
            };
            println!(
                "{:<32}{:<32}{default:>9}{opened:>13}",
                &id[..id.len().min(32)],
                &name[..name.len().min(32)]
            );
        }
        super::forget_output_devices();
        let t = Instant::now();
        let offered = super::output_devices(false);
        let listed = t.elapsed();
        super::forget_output_devices();
        let with_raw = super::output_devices(true);

        println!(
            "\n{enumerated} PCMs reported by the cpal host, in {:.2} ms — and \
             the picker offers {} of them.",
            listed.as_secs_f64() * 1000.0,
            offered.len(),
        );
        println!("\n=== what the picker actually lists ===");
        for d in &offered {
            println!("  {:<58}{}", d.id, d.description);
        }
        println!("\n=== and with EXCLUSIVE on ===");
        for d in &with_raw {
            println!("  {:<58}{}", d.id, d.description);
        }
        println!(
            "\nOn Linux those are the sound server's sinks, which is what \
             pavucontrol shows; the host's own list is alsa-lib's PCM \
             configuration, most of which is plugins and cards with no active \
             profile. On Windows and macOS the two are the same list."
        );
    }

    /// Every sink the picker offers really opens, and its callbacks really run:
    ///
    /// ```text
    /// cargo test --release -p audio -- --ignored --nocapture every_offered_sink_opens
    /// ```
    ///
    /// Asserted, not printed: a picker that lists a device it cannot open is
    /// the failure this whole list exists to end. It plays silence — the shared
    /// state is idle, so `fill` writes zeros.
    ///
    /// What this does *not* prove is that the audio lands on the sink asked for
    /// rather than on the default; both look identical from inside the process.
    /// That was established separately, by aiming a 440 Hz tone at a temporary
    /// null sink through this same `PULSE_SINK` path and reading the routing
    /// back out of the server (`target.object` on the resulting node, 2026-09-11
    /// — it was the sink asked for). Re-verify that way, not from in here.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "opens the real output devices"]
    fn every_offered_sink_opens() {
        super::forget_output_devices();
        let offered = super::output_devices(false);
        let sinks: Vec<_> = offered
            .iter()
            .filter(|d| d.id.starts_with(super::SINK_PREFIX))
            .collect();
        if sinks.is_empty() {
            println!("no sound server on this machine; nothing to check");
            return;
        }
        for d in sinks {
            let (_out, shared, active) =
                super::Output::open(Some(&d.id), None).unwrap_or_else(|e| {
                    panic!("the picker offers {:?} but it will not open: {e}", d.id)
                });
            std::thread::sleep(Duration::from_millis(200));
            let callbacks = shared.callbacks.load(RELAXED);
            println!(
                "  {:<58}{} Hz {}ch, {callbacks} callbacks in 200 ms",
                d.description, shared.out_rate, shared.out_channels
            );
            assert_eq!(
                active.as_deref(),
                Some(d.id.as_str()),
                "opened something other than the sink asked for"
            );
            assert!(
                callbacks > 0,
                "{:?} opened but its callbacks never ran",
                d.id
            );
        }
    }

    /// A track really plays on a sink the picker offers — the end of the path
    /// the settings panel drives, not just the device open:
    ///
    /// ```text
    /// cargo test --release -p audio -- --ignored --nocapture plays_on_a_selected_sink
    /// ```
    ///
    /// Audible on purpose, at low volume: a silent pass would also be what a
    /// stream routed to the wrong place looks like from in here. The assertion
    /// is the play clock — it has to move, which is the thing that stopped
    /// moving when picking a device could kill the engine.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "opens the real output device and makes a sound"]
    fn plays_on_a_selected_sink() {
        use crate::engine::AudioEngine;

        super::forget_output_devices();
        let Some(sink) = super::output_devices(false)
            .into_iter()
            .find(|d| d.id.starts_with(super::SINK_PREFIX))
        else {
            println!("no sound server on this machine; nothing to play through");
            return;
        };
        let track = concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/demo.mp3");
        let engine =
            AudioEngine::new(Vec::new(), Some(&sink.id), None).expect("the picker offered it");
        assert_eq!(engine.active_output_device(), Some(sink.id.as_str()));
        assert_eq!(
            engine.active_output_hardware(),
            Some(sink.description.as_str())
        );
        engine.set_volume(0.2);
        engine.load(track);
        engine.play();
        std::thread::sleep(Duration::from_millis(1_500));
        let played = engine.position_secs();
        println!(
            "played {played:.2}s of demo.mp3 through {:?}",
            sink.description
        );
        assert!(played > 0.5, "the play clock barely moved: {played:.3}s");
    }

    /// What each device would actually open at, per source rate — the other
    /// half of the picture [`output_devices`] shows:
    ///
    /// ```text
    /// cargo test --release -p audio -- --ignored --nocapture source_rates
    /// ```
    ///
    /// Printed, not asserted. A row where every column reads back the rate it
    /// was asked for is a device the player can follow exactly; one that pins
    /// to a single rate resamples everything to it, as before.
    #[test]
    #[ignore = "measurement report, printed rather than asserted"]
    fn source_rates() {
        use cpal::traits::HostTrait;

        const WANTED: [u32; 5] = [44_100, 48_000, 88_200, 96_000, 192_000];
        println!("\n=== rate each device opens at, per source rate ===");
        print!("{:<34}{:>8}", "id", "format");
        for w in WANTED {
            print!("{w:>9}");
        }
        println!();
        for d in cpal::default_host().output_devices().unwrap() {
            let Some(id) = super::device_id(&d) else {
                continue;
            };
            // Only the ones that open; the rest are covered by the other report.
            let Ok((cfg, _)) = super::choose_config(&d, None) else {
                continue;
            };
            print!(
                "{:<34}{:>8}",
                &id[..id.len().min(34)],
                format!("{:?}", cfg.sample_format())
            );
            for w in WANTED {
                match super::choose_config(&d, Some(w)) {
                    Ok((c, _)) => print!("{:>9}", c.sample_rate()),
                    Err(_) => print!("{:>9}", "-"),
                }
            }
            println!();
        }
    }

    /// Opening at a rate the device does not default to, on the real host —
    /// the half of source-rate following that a selection test cannot reach:
    ///
    /// ```text
    /// cargo test --release -p audio -- --ignored --nocapture opens_at_a_requested_rate
    /// ```
    ///
    /// Asserted rather than printed, because there is a right answer: the
    /// stream has to come up at the rate asked for and its callbacks have to
    /// run. It plays silence — the shared state is idle, so `fill` writes
    /// zeros.
    #[test]
    #[ignore = "opens the real output device"]
    fn opens_at_a_requested_rate() {
        let (_out, base, _) = super::Output::open(None, None).expect("no output device");
        let default_rate = base.out_rate;
        drop(_out);
        // Somewhere the device is not already sitting, so this proves the rate
        // was acted on rather than inherited.
        let want = if default_rate == 48_000 {
            44_100
        } else {
            48_000
        };

        let (_out, shared, _) = super::Output::open(None, Some(want)).expect("could not reopen");
        assert_eq!(
            shared.out_rate, want,
            "asked for {want} Hz, opened at {} (device default {default_rate})",
            shared.out_rate
        );
        std::thread::sleep(Duration::from_millis(300));
        let callbacks = shared.callbacks.load(RELAXED);
        println!("default {default_rate} Hz, opened {want} Hz, {callbacks} callbacks in 300 ms");
        assert!(
            callbacks > 0,
            "the stream opened at {want} Hz but never ran a callback"
        );
    }

    // --- The late-callback instrument ---
    //
    // Same discipline as the underrun tests above, and the reason this
    // instrument exists at all: `pw-top`'s ERR column was checked against a
    // deliberate 1.2-second `SIGSTOP` of the player and did not move, so its
    // zero reading said nothing. These feed a stall that is definitely present
    // and check that it registers — synthetically here, and against the real
    // device in the ignored test at the end.

    /// A 50 ms period at 48 kHz — the smallest output buffer the player offers.
    const RATE: u32 = 48_000;
    const PERIOD_FRAMES: usize = 2_400;
    const PERIOD: Duration = Duration::from_millis(50);

    #[test]
    fn a_deliberate_stall_registers_as_a_late_callback() {
        let s = Shared::new(RATE, 2);
        let t0 = Instant::now();
        note_callback(&s, None, t0, None);
        // The stall the pw-top reading missed: 1.2 s, 24 periods' worth.
        note_callback(
            &s,
            Some((t0, PERIOD_FRAMES)),
            t0 + Duration::from_millis(1_200),
            None,
        );
        assert_eq!(s.callbacks.load(RELAXED), 2);
        assert_eq!(s.late_callbacks.load(RELAXED), 1);
        assert_eq!(s.callback_gap_peak_us.load(RELAXED), 1_200_000);
        assert_eq!(s.callback_period_us.load(RELAXED), 50_000);
    }

    #[test]
    fn ordinary_jitter_is_not_late() {
        let s = Shared::new(RATE, 2);
        let t0 = Instant::now();
        // Gaps either side of the period, and one right on the threshold: a
        // healthy stream must leave the counter at zero or it reports nothing.
        for gap in [PERIOD / 2, PERIOD, PERIOD * 3 / 2, PERIOD * LATE_FACTOR] {
            note_callback(&s, Some((t0, PERIOD_FRAMES)), t0 + gap, None);
        }
        assert_eq!(s.late_callbacks.load(RELAXED), 0);
        assert_eq!(s.callbacks.load(RELAXED), 4);
        assert_eq!(
            s.callback_gap_peak_us.load(RELAXED),
            100_000,
            "the peak gap is recorded whether or not it counts as late"
        );
    }

    #[test]
    fn the_first_callback_of_a_stream_has_nothing_to_measure_against() {
        let s = Shared::new(RATE, 2);
        note_callback(&s, None, Instant::now(), None);
        assert_eq!(s.callbacks.load(RELAXED), 1);
        assert_eq!(s.late_callbacks.load(RELAXED), 0);
        assert_eq!(s.callback_gap_peak_us.load(RELAXED), 0);
    }

    /// The same validation against the live instrument rather than a synthetic
    /// gap: open the real device and stop the whole process for 1.2 s, the
    /// exact fault `pw-top` failed to see. Ignored by default — it needs an
    /// output device and takes ~3 s.
    ///
    /// ```text
    /// cargo test --release -p audio -- --ignored --nocapture stall
    /// ```
    #[test]
    #[ignore]
    fn a_deliberate_stall_of_the_process_is_seen_by_the_live_instrument() {
        use super::Output;
        let (_output, shared, _device) = Output::open(None, None).expect("no output device");
        // From outside: once this process is stopped, nothing inside it runs.
        let pid = std::process::id();
        let mut helper = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!(
                "sleep 1; kill -STOP {pid}; sleep 1.2; kill -CONT {pid}"
            ))
            .spawn()
            .expect("could not spawn the stall helper");
        // Wall clock, so it spans the stop and leaves ~0.8 s of callbacks after.
        std::thread::sleep(Duration::from_secs(3));
        let _ = helper.wait();

        let callbacks = shared.callbacks.load(RELAXED);
        let late = shared.late_callbacks.load(RELAXED);
        let gap_peak_us = shared.callback_gap_peak_us.load(RELAXED);
        let work_peak_us = shared.callback_work_peak_us.load(RELAXED);
        let period_us = shared.callback_period_us.load(RELAXED);
        let lead_min_us = shared.callback_lead_min_us.load(RELAXED);
        println!(
            "callbacks={callbacks} late={late} \
             gap_peak={:.1}ms work_peak={:.3}ms period={:.1}ms lead_min={:.1}ms",
            gap_peak_us as f64 / 1000.0,
            work_peak_us as f64 / 1000.0,
            period_us as f64 / 1000.0,
            lead_min_us as f64 / 1000.0,
        );
        assert!(callbacks > 0, "the stream produced no callbacks at all");
        assert!(late >= 1, "a 1.2 s stop of the process went unnoticed");
        assert!(
            gap_peak_us >= 1_000_000,
            "the worst gap was {gap_peak_us} us, not the ~1.2 s stall"
        );
        // The other half of the instrument: the device's own delay must be
        // readable at all, or `lead_min` is a field that never says anything.
        assert_ne!(
            lead_min_us,
            u64::MAX,
            "the device reported no delay, so the lead is unmeasurable here"
        );
    }

    /// The measurement the instrument was built for, now that it is known to
    /// register a fault: does the callback run late in the condition this was
    /// suspected in — a busy machine? Plays the demo track through the real
    /// device at zero volume with every core saturated, then reports both
    /// counters. Ignored — it needs an output device and takes ~30 s.
    ///
    /// `LOAD_SPINNERS` sets the number of load threads (default: two per core);
    /// `0` gives the unloaded baseline the loaded runs are read against.
    /// `LOAD_WARMUP_MS` sets how long playback runs before the load starts and
    /// the measurement begins (default 2000); `0` puts stream open, ring prefill
    /// and decoder spin-up under the load too, which is the harder regime.
    ///
    /// ```text
    /// cargo test --release -p audio -- --ignored --nocapture under_load
    /// ```
    #[test]
    #[ignore]
    fn output_callback_timing_under_load() {
        use crate::engine::AudioEngine;
        use std::sync::atomic::AtomicBool;

        let track = concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/demo.mp3");
        let engine = AudioEngine::new(Vec::new(), None, None).expect("no output device");
        engine.set_volume(0.0); // measured, not listened to
        engine.load(track);
        engine.play();
        // Warm up before measuring: opening the stream and prefilling the
        // device buffer produces one long gap that is not a scheduling fault,
        // and it would otherwise sit in every peak for the rest of the run.
        // The snapshot is reported too, so that claim stays checkable.
        let warmup = std::env::var("LOAD_WARMUP_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2_000);
        std::thread::sleep(Duration::from_millis(warmup));
        let warm = engine.callback_timing();

        // The compositor repaint this was suspected of, scaled up until it
        // cannot be missed: two spinning threads per core, for the whole run.
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let cores = std::thread::available_parallelism().map_or(8, |n| n.get());
        let threads = std::env::var("LOAD_SPINNERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2 * cores);
        let spinners: Vec<_> = (0..threads)
            .map(|_| {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    let mut x = 0u64;
                    while !stop.load(RELAXED) {
                        x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                    }
                    x
                })
            })
            .collect();
        std::thread::sleep(Duration::from_secs(25));
        stop.store(true, RELAXED);
        for s in spinners {
            let _ = s.join();
        }

        let t = engine.callback_timing();
        let (underruns, silent_frames) = engine.underruns();
        let ms = |us: u64| us as f64 / 1000.0;
        println!(
            "load {threads} spinners on {cores} cores, {warmup}ms warm-up, \
             {:.0}s played, period={:.2}ms\n  \
             warm-up:  callbacks={} late={} gap_peak={:.2}ms work_peak={:.2}ms\n  \
             measured: callbacks={} late={} gap_peak={:.2}ms work_peak={:.2}ms\n  \
             lead_min={:?}ms underruns={underruns} silent_frames={silent_frames}",
            engine.position_secs(),
            ms(t.period_us),
            warm.callbacks,
            warm.late,
            ms(warm.gap_peak_us),
            ms(warm.work_peak_us),
            t.callbacks - warm.callbacks,
            t.late - warm.late,
            ms(t.gap_peak_us),
            ms(t.work_peak_us),
            t.lead_min_us.map(ms),
        );
        assert!(t.callbacks > 0, "the stream produced no callbacks at all");
    }

    #[test]
    fn a_paused_stream_is_not_an_underrun() {
        let s = playing();
        s.active.store(false, RELAXED);
        let mut data = [1.0f32; 8];
        let mut staging = Vec::new();
        fill(&mut data, &s, 2, &mut staging, &mut Tpdf::new());
        assert_eq!(s.underruns.load(RELAXED), 0);
        assert_eq!(data, [0.0; 8], "a paused stream still emits silence");
    }
}

#[cfg(test)]
#[path = "dither_response.rs"]
mod dither_response;
