//! The **Output stage**: owns the cpal device stream and (via [`Shared`]) the
//! PCM ring buffer + play timing. This mirrors Winamp's output plugin — the one
//! stage that owns buffering, which is what makes fades/crossfade tractable. The
//! decoder-thread controller produces interleaved samples and hands them to the
//! buffer ([`Shared::push_output`]); this stage drains them to the device,
//! applying volume · balance · master-fade.

use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::engine::AudioError;
use crate::shared::{Shared, RELAXED};

/// Handle to the running output device. Dropping it stops playback.
pub(crate) struct Output {
    _stream: cpal::Stream,
}

impl Output {
    /// Open the default output device, size a [`Shared`] to its rate/channels,
    /// and start the (idle) output stream. Returns the stage handle plus the
    /// shared state the rest of the engine talks to.
    pub(crate) fn open() -> Result<(Self, Arc<Shared>), AudioError> {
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

        tracing::info!(
            out_rate,
            out_channels,
            ?sample_format,
            "output stage opened"
        );
        Ok((Self { _stream: stream }, shared))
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
    device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| fill(data, &shared, channels),
        |err| tracing::error!(?err, "audio output stream error"),
        None,
    )
}

/// Output callback: emit gain-scaled samples while playing, else silence.
fn fill<T>(data: &mut [T], shared: &Shared, channels: usize)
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
                    let v = s * vol * mg * bal;
                    *slot = T::from_sample(v);
                    frame_sum += v;
                    ch_i += 1;
                    if ch_i == channels {
                        viz.push(frame_sum / channels as f32);
                        frame_sum = 0.0;
                        ch_i = 0;
                        // Advance the master-gain ramp one frame toward target.
                        if mg < target {
                            mg = (mg + step).min(target);
                        } else if mg > target {
                            mg = (mg - step).max(target);
                        }
                    }
                    written += 1;
                }
                None => break, // underrun
            }
        }
        drop(viz);
        drop(buf);
        shared.set_master_gain(mg);
        let frames = (written / channels) as u64;
        if frames > 0 {
            shared.played_frames.fetch_add(frames, RELAXED);
        }
    }

    for slot in data.iter_mut().skip(written) {
        *slot = silence;
    }
}
