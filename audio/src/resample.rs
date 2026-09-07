//! Streaming windowed-sinc resampler + channel remapping.
//!
//! Converts decoded interleaved `f32` frames from the source rate/channel count
//! to the output device's rate/channels. Rate conversion uses `rubato`'s
//! band-limited windowed-sinc interpolator ([`SincFixedIn`]) for high quality
//! (no aliasing on downsampling, minimal high-frequency roll-off); channel
//! mapping is a simple up-mix/down-mix done before resampling.
//!
//! `rubato` works on fixed-size, per-channel (planar) blocks, while the decoder
//! hands us variable-size interleaved chunks. This type bridges the two: it
//! de-interleaves into per-channel accumulators, runs full [`CHUNK`]-frame
//! blocks through the resampler as they fill, and re-interleaves the output. A
//! sub-block tail (< [`CHUNK`] frames) is retained for the next call. When the
//! source and output rates match, the resampler is bypassed entirely (channel
//! mapping only), so same-rate playback is exact and zero-latency.

use rubato::{
    Resampler as _, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

/// Input frames per resampler block. ~23 ms at 44.1 kHz — small enough to stay
/// well under the engine's half-second buffer target.
const CHUNK: usize = 1024;

/// Resamples and channel-maps interleaved `f32` frames.
pub struct Resampler {
    out_channels: usize,
    /// `None` when in/out rates match (channel-map passthrough, no rate change).
    inner: Option<SincFixedIn<f32>>,
    /// Per-channel input awaiting a full [`CHUNK`]-frame block (planar).
    in_buf: Vec<Vec<f32>>,
    /// Per-channel output scratch, each sized to the resampler's max block.
    out_buf: Vec<Vec<f32>>,
    /// Scratch: input mapped to `out_channels` (interleaved).
    mapped: Vec<f32>,
    /// `out_rate / in_rate`, for sizing the flush.
    ratio: f64,
    /// Real (non-padding) input frames accepted so far.
    in_frames: u64,
    /// Output frames emitted so far.
    out_frames: u64,
}

impl Resampler {
    /// Create a resampler from `in_rate` to `out_rate`, producing `out_channels`.
    /// The input channel count is supplied per chunk in [`Resampler::process`].
    pub fn new(in_rate: u32, out_rate: u32, out_channels: usize) -> Self {
        let ch = out_channels.max(1);
        let inner = if in_rate == out_rate {
            None
        } else {
            let params = SincInterpolationParameters {
                sinc_len: 128,
                f_cutoff: 0.95,
                oversampling_factor: 128,
                interpolation: SincInterpolationType::Cubic,
                window: WindowFunction::BlackmanHarris2,
            };
            // ratio = out/in; fixed ratio (no live changes), so relative max = 1.0.
            let r =
                SincFixedIn::<f32>::new(out_rate as f64 / in_rate as f64, 1.0, params, CHUNK, ch)
                    .expect("construct sinc resampler");
            Some(r)
        };
        let out_block = inner.as_ref().map(|r| r.output_frames_max()).unwrap_or(0);
        Self {
            out_channels: ch,
            inner,
            in_buf: vec![Vec::new(); ch],
            out_buf: vec![vec![0.0; out_block]; ch],
            mapped: Vec::new(),
            ratio: out_rate as f64 / in_rate as f64,
            in_frames: 0,
            out_frames: 0,
        }
    }

    /// Resample one input chunk, appending output frames to `out`.
    pub fn process(&mut self, input: &[f32], in_channels: usize, out: &mut Vec<f32>) {
        let ch = self.out_channels;
        self.mapped.clear();
        map_channels(input, in_channels, ch, &mut self.mapped);

        // Same-rate: channel-mapped passthrough.
        if self.inner.is_none() {
            out.extend_from_slice(&self.mapped);
            return;
        }

        // De-interleave the mapped frames into the per-channel accumulators.
        let frames = self.mapped.len() / ch;
        for f in 0..frames {
            for c in 0..ch {
                self.in_buf[c].push(self.mapped[f * ch + c]);
            }
        }
        self.in_frames += frames as u64;

        self.run_blocks(out);
    }

    /// Flush the stream at end-of-input: pad the buffered sub-block tail and
    /// the sinc filter's group delay with silence, run it through, and trim the
    /// output to exactly `in_frames × ratio` total frames. Without this, up to
    /// ~23 ms went missing at every track end — audible as a tiny gap in
    /// otherwise gapless playback. Terminal: feed no more input afterwards.
    /// No-op in same-rate passthrough mode (which holds no state).
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        if self.inner.is_none() {
            return;
        }
        // Pad with at least one full block of silence — comfortably more than
        // the filter delay (sinc_len/2 input frames) — rounded up to whole
        // blocks (SincFixedIn only accepts full CHUNK-frame input). Excess
        // output past the expected total is trimmed below, so over-padding
        // costs a little compute but never appends audible silence.
        let padded = (self.in_buf[0].len() + CHUNK).div_ceil(CHUNK) * CHUNK;
        for buf in &mut self.in_buf {
            buf.resize(padded, 0.0);
        }
        let start = out.len();
        let before = self.out_frames;
        self.run_blocks(out);
        let expected = (self.in_frames as f64 * self.ratio).round() as u64;
        let want = expected.saturating_sub(before) as usize;
        out.truncate(start + want * self.out_channels);
        self.out_frames = self.out_frames.min(expected);
    }

    /// Run full CHUNK-frame blocks while enough input is buffered, appending
    /// re-interleaved output frames to `out`.
    fn run_blocks(&mut self, out: &mut Vec<f32>) {
        let ch = self.out_channels;
        while self.in_buf[0].len() >= CHUNK {
            let written = {
                let ins: Vec<&[f32]> = self.in_buf.iter().map(|b| &b[..CHUNK]).collect();
                match self.inner.as_mut().unwrap().process_into_buffer(
                    &ins,
                    &mut self.out_buf,
                    None,
                ) {
                    Ok((_read, written)) => written,
                    Err(e) => {
                        tracing::warn!(error = %e, "resample block failed");
                        break;
                    }
                }
            };
            for c in 0..ch {
                self.in_buf[c].drain(..CHUNK);
            }
            // Re-interleave the produced frames.
            out.reserve(written * ch);
            for f in 0..written {
                for c in 0..ch {
                    out.push(self.out_buf[c][f]);
                }
            }
            self.out_frames += written as u64;
        }
    }
}

/// Map interleaved `in_channels` frames to `out_channels`, appending to `out`.
fn map_channels(input: &[f32], in_channels: usize, out_channels: usize, out: &mut Vec<f32>) {
    if in_channels == out_channels {
        out.extend_from_slice(input);
        return;
    }
    let frames = input.len() / in_channels;
    for f in 0..frames {
        let frame = &input[f * in_channels..f * in_channels + in_channels];
        match (in_channels, out_channels) {
            (1, _) => out.extend(std::iter::repeat_n(frame[0], out_channels)),
            (2, 1) => out.push((frame[0] + frame[1]) * 0.5),
            _ => {
                for c in 0..out_channels {
                    out.push(frame.get(c).copied().unwrap_or(0.0));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Resampler, map_channels};

    #[test]
    fn mono_to_stereo_duplicates() {
        let mut out = Vec::new();
        map_channels(&[0.5, -0.5], 1, 2, &mut out);
        assert_eq!(out, vec![0.5, 0.5, -0.5, -0.5]);
    }

    #[test]
    fn stereo_to_mono_averages() {
        let mut out = Vec::new();
        map_channels(&[1.0, 0.0, 0.0, 1.0], 2, 1, &mut out);
        assert_eq!(out, vec![0.5, 0.5]);
    }

    #[test]
    fn same_rate_passthrough_preserves_frame_count() {
        // Equal rates bypass the resampler: output frames track input exactly.
        let mut r = Resampler::new(48_000, 48_000, 1);
        let mut out = Vec::new();
        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        r.process(&input, 1, &mut out);
        assert_eq!(out.len(), 100);
    }

    #[test]
    fn upsampling_produces_more_frames() {
        let mut r = Resampler::new(44_100, 48_000, 1);
        let mut out = Vec::new();
        // Feed several blocks so at least one full CHUNK is processed.
        let input = vec![0.0f32; 8192];
        r.process(&input, 1, &mut out);
        // ~48000/44100 as many output frames per consumed input frame.
        assert!(out.len() > 4000, "expected upsampling, got {}", out.len());
    }

    #[test]
    fn downsampling_produces_fewer_frames() {
        let mut r = Resampler::new(48_000, 24_000, 2);
        let mut out = Vec::new();
        // Stereo: 8192 frames = 16384 interleaved samples.
        let input = vec![0.0f32; 16_384];
        r.process(&input, 2, &mut out);
        let out_frames = out.len() / 2;
        assert!(out_frames > 0, "expected some output");
        // Roughly half the consumed input frames (minus filter latency).
        assert!(
            out_frames < 6000,
            "expected downsampling, got {out_frames} frames"
        );
    }

    #[test]
    fn flush_recovers_the_tail_and_matches_expected_length() {
        // 44.1k→48k: feed a non-multiple of the 1024-frame block, then flush.
        // Total output must be (input × ratio) frames — nothing dropped at EOF,
        // and no trailing padding silence appended either.
        let in_frames = 5000usize; // 4 full blocks + a 904-frame tail
        let mut r = Resampler::new(44_100, 48_000, 1);
        let input: Vec<f32> = (0..in_frames)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 44_100.0).sin())
            .collect();
        let mut out = Vec::new();
        r.process(&input, 1, &mut out);
        let before_flush = out.len();
        r.flush(&mut out);
        let expected = (in_frames as f64 * 48_000.0 / 44_100.0).round() as usize;
        assert_eq!(
            out.len(),
            expected,
            "flush should complete the stream exactly"
        );
        // The flushed tail must contain real signal, not just silence.
        let tail_peak = out[before_flush..]
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(
            tail_peak > 0.5,
            "flushed tail should carry the sine, got peak {tail_peak}"
        );
    }

    #[test]
    fn flush_is_a_noop_for_passthrough() {
        let mut r = Resampler::new(48_000, 48_000, 2);
        let mut out = Vec::new();
        r.process(&[0.1; 64], 2, &mut out);
        let len = out.len();
        r.flush(&mut out);
        assert_eq!(out.len(), len);
    }

    #[test]
    fn sine_resamples_without_blowing_up() {
        // A 1 kHz tone resampled 44.1k→48k should stay bounded (no NaN/clipping
        // blow-up from the filter), exercising the real sinc path end to end.
        let mut r = Resampler::new(44_100, 48_000, 1);
        let input: Vec<f32> = (0..16_384)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 44_100.0).sin())
            .collect();
        let mut out = Vec::new();
        r.process(&input, 1, &mut out);
        assert!(!out.is_empty());
        assert!(
            out.iter().all(|s| s.is_finite() && s.abs() < 1.5),
            "resampled sine should stay bounded and finite"
        );
    }
}
