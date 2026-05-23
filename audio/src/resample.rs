//! Streaming linear resampler + channel remapping.
//!
//! Converts decoded interleaved `f32` frames from the source rate/channel count
//! to the output device's rate/channels, maintaining interpolation state across
//! chunks so packet boundaries don't click. Linear interpolation is modest
//! quality but glitch-free; a higher-quality (sinc) resampler can replace it
//! later without changing the interface.

/// Resamples and channel-maps interleaved `f32` frames.
#[derive(Debug)]
pub struct Resampler {
    out_channels: usize,
    /// Input frames advanced per output frame (`in_rate / out_rate`).
    step: f64,
    /// Next output sample position, in input-frame units relative to the current
    /// chunk (index -1 = previous chunk's last frame).
    pos: f64,
    /// Previous chunk's final frame, for interpolation across the boundary.
    last_frame: Vec<f32>,
    have_last: bool,
    /// Scratch: input mapped to `out_channels` (interleaved).
    mapped: Vec<f32>,
}

impl Resampler {
    /// Create a resampler from `in_rate` to `out_rate`, producing `out_channels`.
    /// The input channel count is supplied per chunk in [`Resampler::process`].
    pub fn new(in_rate: u32, out_rate: u32, out_channels: usize) -> Self {
        Self {
            out_channels,
            step: in_rate as f64 / out_rate as f64,
            pos: 0.0,
            last_frame: vec![0.0; out_channels],
            have_last: false,
            mapped: Vec::new(),
        }
    }

    /// Resample one input chunk, appending output frames to `out`.
    pub fn process(&mut self, input: &[f32], in_channels: usize, out: &mut Vec<f32>) {
        let ch = self.out_channels;
        self.mapped.clear();
        map_channels(input, in_channels, ch, &mut self.mapped);
        let frames = self.mapped.len() / ch;
        if frames == 0 {
            return;
        }

        // Generate output frames whose source position falls within this chunk
        // (between virtual index -1 = last_frame and frames-1). The tail is
        // carried to the next chunk.
        while self.pos < frames as f64 - 1.0 {
            let base = self.pos.floor();
            let frac = (self.pos - base) as f32;
            let i0 = base as isize;
            for c in 0..ch {
                let s0 = self.sample_at(i0, c);
                let s1 = self.sample_at(i0 + 1, c);
                out.push(s0 + (s1 - s0) * frac);
            }
            self.pos += self.step;
        }

        // Re-base position into the next chunk's index space and stash the tail.
        self.pos -= frames as f64;
        let tail = &self.mapped[(frames - 1) * ch..frames * ch];
        self.last_frame.clear();
        self.last_frame.extend_from_slice(tail);
        self.have_last = true;
    }

    /// Sample the mapped buffer at virtual frame `idx`, channel `c`.
    /// `idx == -1` reads the previous chunk's last frame.
    fn sample_at(&self, idx: isize, c: usize) -> f32 {
        let ch = self.out_channels;
        if idx < 0 {
            if self.have_last {
                self.last_frame[c]
            } else {
                self.mapped[c] // first chunk: clamp to first frame
            }
        } else {
            let i = idx as usize;
            let frames = self.mapped.len() / ch;
            let i = i.min(frames - 1);
            self.mapped[i * ch + c]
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
        // step == 1.0: output frame count tracks input (within 1 frame of latency).
        let mut r = Resampler::new(48_000, 48_000, 1);
        let mut out = Vec::new();
        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        r.process(&input, 1, &mut out);
        assert!((out.len() as i32 - 100).abs() <= 1, "got {}", out.len());
    }

    #[test]
    fn upsampling_produces_more_frames() {
        let mut r = Resampler::new(44_100, 48_000, 1);
        let mut out = Vec::new();
        let input = vec![0.0f32; 4410];
        r.process(&input, 1, &mut out);
        // ~48000/44100 as many output frames.
        assert!(out.len() > 4410, "expected upsampling, got {}", out.len());
    }
}
