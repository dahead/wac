//! The **Output stage**: owns the cpal device stream and (via [`Shared`]) the
//! PCM ring buffer + play timing. This mirrors Winamp's output plugin — the one
//! stage that owns buffering, which is what makes fades/crossfade tractable. The
//! decoder-thread controller produces interleaved samples and hands them to the
//! buffer ([`Shared::push_output`]); this stage drains them to the device,
//! applying volume · balance · master-fade.

use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::engine::AudioError;
use crate::shared::{RELAXED, Shared};

/// Handle to the running output device. Dropping it stops playback.
pub(crate) struct Output {
    _stream: cpal::Stream,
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

impl Output {
    /// Open an output device, size a [`Shared`] to its rate/channels, and start
    /// the (idle) output stream. `want` selects a device by name; `None` (or an
    /// unknown name) uses the system default. Returns the stage handle, the
    /// shared state, and the name actually opened (`None` = system default).
    pub(crate) fn open(
        want: Option<&str>,
    ) -> Result<(Self, Arc<Shared>, Option<String>), AudioError> {
        let host = cpal::default_host();
        // Resolve the requested device by name, falling back to the default.
        let (device, active_name) = match want {
            Some(name) => match host.output_devices().ok().and_then(|mut ds| {
                ds.find(|d| {
                    d.description()
                        .ok()
                        .map(|desc| desc.name().to_string())
                        .as_deref()
                        == Some(name)
                })
            }) {
                Some(d) => (d, Some(name.to_string())),
                None => {
                    tracing::warn!(
                        device = name,
                        "requested output device not found; using default"
                    );
                    (
                        host.default_output_device()
                            .ok_or(AudioError::NoOutputDevice)?,
                        None,
                    )
                }
            },
            None => (
                host.default_output_device()
                    .ok_or(AudioError::NoOutputDevice)?,
                None,
            ),
        };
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

        tracing::info!(
            out_rate,
            out_channels,
            ?sample_format,
            device = active_name.as_deref().unwrap_or("<default>"),
            "output stage opened"
        );
        Ok((Self { _stream: stream }, shared, active_name))
    }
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
    // Reused per-callback f32 staging buffer the ring is drained into. Grows to
    // the device's period size on the first callback, then never reallocates.
    let mut staging: Vec<f32> = Vec::new();
    device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            fill(data, &shared, channels, &mut staging)
        },
        |err| tracing::error!(?err, "audio output stream error"),
        None,
    )
}

/// Output callback: emit gain-scaled samples while playing, else silence.
fn fill<T>(data: &mut [T], shared: &Shared, channels: usize, staging: &mut Vec<f32>)
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let silence = T::from_sample(0.0f32);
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
        staging.resize(data.len(), 0.0);
        // One bulk lock-free drain. The controller pushes whole frames, so this
        // yields whole frames; anything short is an underrun (rest stays silent).
        let got = shared.buffer.pop(staging);
        let frames = got / channels;
        for f in 0..frames {
            let base = f * channels;
            let mut frame_l = 0.0f32;
            let mut frame_r = 0.0f32;
            for c in 0..channels {
                // Balance: attenuate the L/R channels (channels 0/1) of each
                // frame; leave any further channels unchanged.
                let bal = match c {
                    0 => lg,
                    1 => rg,
                    _ => 1.0,
                };
                let v = staging[base + c] * vol * mg * bal;
                data[base + c] = T::from_sample(v);
                // Tap left/right for the stereo visualizer; mono output (1ch)
                // feeds both channels the same value.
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
            // Advance the master-gain ramp one frame toward target.
            if mg < target {
                mg = (mg + step).min(target);
            } else if mg > target {
                mg = (mg - step).max(target);
            }
        }
        written = frames * channels;
        shared.set_master_gain(mg);
        if frames > 0 {
            shared.played_frames.fetch_add(frames as u64, RELAXED);
        }
    }

    for slot in data.iter_mut().skip(written) {
        *slot = silence;
    }
}
