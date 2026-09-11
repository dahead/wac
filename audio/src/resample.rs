//! Streaming resampler + channel remapping.
//!
//! Converts decoded interleaved `f32` frames from the source rate/channel count
//! to the output device's rate/channels. Rate conversion uses `rubato`'s FFT
//! overlap-add kernel ([`FftFixedIn`]) at the exact rational ratio — 147:160
//! for 44.1 kHz into a 48 kHz device — which is what a fixed per-track ratio
//! calls for; channel mapping is a simple up-mix/down-mix done before
//! resampling.
//!
//! The windowed-sinc interpolator ([`SincFixedIn`]) this used to run is kept as
//! [`Kind::Sinc`], as the reference the FFT kernel's quality is checked against
//! rather than as a choice anyone makes: measured on tones from 100 Hz to
//! 19 kHz, the two sit within a decibel of each other and both below the
//! measurement's own floor, while the FFT kernel keeps more of the top octave
//! (the sinc path cuts at 0.95·Nyquist) and costs about an eighth as much.
//!
//! Channel mapping folds the source layout onto the device's channel count via
//! [`crate::channels`], which reads the file's own channel mask — so a 5.1
//! stream folded to stereo keeps its centre channel instead of dropping it.
//!
//! `rubato` works on fixed-size, per-channel (planar) blocks, while the decoder
//! hands us variable-size interleaved chunks. This type bridges the two: it
//! de-interleaves into per-channel accumulators, runs full [`CHUNK`]-frame
//! blocks through the resampler as they fill, and re-interleaves the output. A
//! sub-block tail (< [`CHUNK`] frames) is retained for the next call. When the
//! source and output rates match, the resampler is bypassed entirely (channel
//! mapping only), so same-rate playback is exact and zero-latency.

use rubato::{
    FftFixedIn, Resampler as _, SincFixedIn, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

use crate::channels::{ChannelRole, MixRows, downmix_rows, front_channels};

/// Input frames per resampler block. ~23 ms at 44.1 kHz — small enough to stay
/// well under the engine's half-second buffer target.
const CHUNK: usize = 1024;

/// Which rate-conversion kernel to use. Playback always uses [`Kind::Fft`]; the
/// sinc path is kept because it is the reference the FFT path is measured
/// against (see the distortion tests below), not as a user-facing choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub enum Kind {
    /// Band-limited windowed-sinc interpolator.
    ///
    /// Only the tests and benchmarks construct this; playback never does. High quality, and the most
    /// expensive thing in the whole production path — roughly seven times the
    /// cost of decoding the MP3 it is resampling.
    Sinc,
    /// FFT overlap-add at the exact rational ratio (147:160 for 44.1k→48k).
    /// The ratio is fixed for a whole track, which is exactly the case this
    /// kernel is built for.
    Fft,
}

/// The rate-conversion kernel. `rubato`'s `Resampler` trait has generic
/// methods, so it cannot be a trait object; the dispatch below is per block
/// (~23 ms of audio), not per sample.
enum Rate {
    Sinc(Box<SincFixedIn<f32>>),
    Fft(Box<FftFixedIn<f32>>),
}

// Neither rubato type is `Debug`; the kernel identity is all a reader needs.
impl std::fmt::Debug for Rate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Rate::Sinc(_) => "Sinc",
            Rate::Fft(_) => "Fft",
        })
    }
}

impl Rate {
    fn output_frames_max(&self) -> usize {
        match self {
            Rate::Sinc(r) => r.output_frames_max(),
            Rate::Fft(r) => r.output_frames_max(),
        }
    }

    /// Output frames to drop at the head so output frame 0 is input frame 0.
    ///
    /// Not simply `output_delay()`: that reports the kernel's group delay, and
    /// `SincFixedIn` already absorbs its own. Measured with an impulse at input
    /// frame 0 (see the tests): the sinc kernel puts it at output frame 0 while
    /// reporting 69, so honouring the report there would shift the stream by
    /// 69 frames rather than align it. The FFT kernel reports 560 and really
    /// does lag by 559.
    fn head_delay(&self) -> usize {
        match self {
            Rate::Sinc(_) => 0,
            Rate::Fft(r) => r.output_delay(),
        }
    }

    /// Resample one full [`CHUNK`]-frame block, returning the frames written.
    fn process(
        &mut self,
        ins: &[&[f32]],
        out: &mut [Vec<f32>],
    ) -> Result<usize, rubato::ResampleError> {
        match self {
            Rate::Sinc(r) => r.process_into_buffer(ins, out, None).map(|(_, w)| w),
            Rate::Fft(r) => r.process_into_buffer(ins, out, None).map(|(_, w)| w),
        }
    }
}

/// How source channels map onto the output's channel count.
#[derive(Debug)]
enum Mix {
    /// Counts already match — copy through untouched.
    Passthrough,
    /// A mono source, played from the output's front channels (`targets`),
    /// with every other channel silent.
    MonoFronts { targets: Vec<usize> },
    /// Fold down to mono/stereo through `rows[out][in]`.
    Matrix { in_channels: usize, rows: MixRows },
    /// No layout worth folding by: copy channel *i* to channel *i*, silence the
    /// rest. Covers upmixing (stereo into a 5.1 device) and the layouts
    /// [`crate::channels`] declines to guess at.
    Positional,
}

/// Resamples and channel-maps interleaved `f32` frames.
pub struct Resampler {
    out_channels: usize,
    /// Precomputed channel mapping — the source layout is fixed per track.
    mix: Mix,
    /// `None` when in/out rates match (channel-map passthrough, no rate change).
    inner: Option<Rate>,
    /// Per-channel input awaiting a full [`CHUNK`]-frame block (planar).
    in_buf: Vec<Vec<f32>>,
    /// Per-channel output scratch, each sized to the resampler's max block.
    out_buf: Vec<Vec<f32>>,
    /// Scratch: input mapped to `out_channels` (interleaved).
    mapped: Vec<f32>,
    /// `out_rate / in_rate`, for sizing the flush.
    ratio: f64,
    /// Output frames the kernel delays the signal by (0 for the sinc kernel,
    /// ~560 — 12 ms — for the FFT one). Dropped from the head of the stream so
    /// output stays sample-aligned with input; without that the exact-length
    /// trim in [`Resampler::flush`] would leave the last 12 ms of every track
    /// inside the resampler, which is audible at a gapless track change.
    delay: usize,
    /// How much of `delay` is still to be dropped.
    delay_left: usize,
    /// Real (non-padding) input frames accepted so far.
    in_frames: u64,
    /// Output frames emitted so far.
    out_frames: u64,
}

impl Resampler {
    /// Create a resampler from `in_rate` to `out_rate`, producing `out_channels`.
    /// `in_roles` is the source's channel layout (see [`crate::channels`]),
    /// which fixes the channel mapping for the whole track; the matching
    /// channel *count* is still supplied per chunk in [`Resampler::process`].
    pub fn new(in_rate: u32, out_rate: u32, out_channels: usize, in_roles: &[ChannelRole]) -> Self {
        Self::with_kind(in_rate, out_rate, out_channels, in_roles, Kind::Fft)
    }

    /// As [`Resampler::new`], with the kernel named explicitly. Only the tests
    /// and the benchmarks ask for anything but [`Kind::Fft`].
    pub fn with_kind(
        in_rate: u32,
        out_rate: u32,
        out_channels: usize,
        in_roles: &[ChannelRole],
        kind: Kind,
    ) -> Self {
        let ch = out_channels.max(1);
        let mix = build_mix(in_roles, ch);
        let inner = if in_rate == out_rate {
            None
        } else {
            Some(match kind {
                Kind::Sinc => {
                    let params = SincInterpolationParameters {
                        sinc_len: 128,
                        f_cutoff: 0.95,
                        oversampling_factor: 128,
                        interpolation: SincInterpolationType::Cubic,
                        window: WindowFunction::BlackmanHarris2,
                    };
                    // ratio = out/in; fixed ratio, so relative max = 1.0.
                    Rate::Sinc(Box::new(
                        SincFixedIn::<f32>::new(
                            out_rate as f64 / in_rate as f64,
                            1.0,
                            params,
                            CHUNK,
                            ch,
                        )
                        .expect("construct sinc resampler"),
                    ))
                }
                // One sub-chunk: the FFT size then covers a whole block, which
                // is where this kernel's quality and its speed both come from.
                Kind::Fft => Rate::Fft(Box::new(
                    FftFixedIn::<f32>::new(in_rate as usize, out_rate as usize, CHUNK, 1, ch)
                        .expect("construct fft resampler"),
                )),
            })
        };
        let out_block = inner.as_ref().map(|r| r.output_frames_max()).unwrap_or(0);
        let delay = inner.as_ref().map(|r| r.head_delay()).unwrap_or(0);
        Self {
            out_channels: ch,
            mix,
            inner,
            in_buf: vec![Vec::new(); ch],
            out_buf: vec![vec![0.0; out_block]; ch],
            mapped: Vec::new(),
            ratio: out_rate as f64 / in_rate as f64,
            delay,
            delay_left: delay,
            in_frames: 0,
            out_frames: 0,
        }
    }

    /// Resample one input chunk, appending output frames to `out`.
    pub fn process(&mut self, input: &[f32], in_channels: usize, out: &mut Vec<f32>) {
        let ch = self.out_channels;

        // Same-rate: channel-mapped passthrough, straight into the caller's
        // buffer — no staging copy at all.
        if self.inner.is_none() {
            map_channels(&self.mix, input, in_channels, ch, out);
            return;
        }

        // When the channel counts already match, the mapping is a copy; feed
        // the de-interleaver from the decoder's buffer directly and skip
        // staging every sample a second time.
        let frames = if matches!(self.mix, Mix::Passthrough) && in_channels == ch {
            deinterleave(input, &mut self.in_buf, ch)
        } else {
            self.mapped.clear();
            map_channels(&self.mix, input, in_channels, ch, &mut self.mapped);
            deinterleave(&self.mapped, &mut self.in_buf, ch)
        };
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
        // Enough silence to push out the buffered tail *and* whatever the
        // kernel is still holding back as delay, rounded up to whole blocks.
        let delay_in = (self.delay as f64 / self.ratio).ceil() as usize;
        let padded = (self.in_buf[0].len() + delay_in + CHUNK).div_ceil(CHUNK) * CHUNK;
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
        let mut consumed = 0;
        while self.in_buf[0].len() - consumed >= CHUNK {
            let written = {
                let ins: Vec<&[f32]> = self
                    .in_buf
                    .iter()
                    .map(|b| &b[consumed..consumed + CHUNK])
                    .collect();
                match self
                    .inner
                    .as_mut()
                    .unwrap()
                    .process(&ins, &mut self.out_buf)
                {
                    Ok(written) => written,
                    Err(e) => {
                        tracing::warn!(error = %e, "resample block failed");
                        break;
                    }
                }
            };
            consumed += CHUNK;
            // Drop the kernel's start-up delay before anything is emitted, so
            // output frame 0 is input frame 0.
            let skip = self.delay_left.min(written);
            self.delay_left -= skip;
            interleave(&self.out_buf, skip, written, out);
            self.out_frames += (written - skip) as u64;
        }
        // One memmove of the sub-block tail per call, not one per block.
        if consumed > 0 {
            for buf in &mut self.in_buf {
                buf.drain(..consumed);
            }
        }
    }
}

/// What each kernel reports as its own delay, for the benchmarks.
#[cfg(test)]
pub(crate) fn reported_delays(in_rate: u32, out_rate: u32) -> (usize, usize) {
    let mk = |kind| {
        Resampler::with_kind(in_rate, out_rate, 1, &[ChannelRole::FrontLeft], kind)
            .inner
            .map(|r| r.head_delay())
            .unwrap_or(0)
    };
    (mk(Kind::Sinc), mk(Kind::Fft))
}

/// The head delay a kernel is constructed with, for the tests.
#[cfg(test)]
pub(crate) fn head_delay_of(kind: Kind) -> usize {
    Resampler::with_kind(44_100, 48_000, 1, &[ChannelRole::FrontLeft], kind).delay
}

/// Where an input impulse actually lands in the output, and how much of it is
/// left: `(frame, peak)`. `output_delay()` is what a kernel *says*; this is what
/// it does. The peak matters — a position alone cannot tell "the impulse is at
/// frame 0" from "the impulse was cut off and frame 0 is the largest crumb
/// left", which is how an over-eager delay skip hides itself.
#[cfg(test)]
pub(crate) fn measured_delay(kind: Kind, skip: usize) -> (usize, f32) {
    let mut r = Resampler::with_kind(44_100, 48_000, 1, &[ChannelRole::FrontLeft], kind);
    r.delay = skip;
    r.delay_left = skip;
    let mut input = vec![0.0f32; 8192];
    input[0] = 1.0;
    let mut out = Vec::new();
    r.process(&input, 1, &mut out);
    let at = (0..out.len())
        .max_by(|&a, &b| out[a].abs().total_cmp(&out[b].abs()))
        .unwrap_or(0);
    (at, out.get(at).copied().unwrap_or(0.0).abs())
}

/// Split interleaved `src` into the per-channel accumulators, returning the
/// frames appended. Stereo — every common case — gets a straight-line path;
/// anything else strides.
fn deinterleave(src: &[f32], dst: &mut [Vec<f32>], ch: usize) -> usize {
    let frames = src.len() / ch;
    for buf in dst.iter_mut() {
        buf.reserve(frames);
    }
    match dst {
        [l, r] if ch == 2 => {
            for frame in src.chunks_exact(2) {
                l.push(frame[0]);
                r.push(frame[1]);
            }
        }
        bufs => {
            for (c, buf) in bufs.iter_mut().enumerate() {
                buf.extend(src[c..].iter().step_by(ch).copied());
            }
        }
    }
    frames
}

/// Interleave frames `skip..end` of the per-channel output buffers onto `out`.
fn interleave(src: &[Vec<f32>], skip: usize, end: usize, out: &mut Vec<f32>) {
    let n = end - skip;
    out.reserve(n * src.len());
    match src {
        [l, r] => {
            for (a, b) in l[skip..end].iter().zip(&r[skip..end]) {
                out.push(*a);
                out.push(*b);
            }
        }
        bufs => {
            for f in skip..end {
                for buf in bufs {
                    out.push(buf[f]);
                }
            }
        }
    }
}

/// Decide, once per track, how `in_roles` folds onto `out_channels`.
fn build_mix(in_roles: &[ChannelRole], out_channels: usize) -> Mix {
    let in_channels = in_roles.len();
    if in_channels == 0 {
        return Mix::Positional;
    }
    if in_channels == out_channels {
        return Mix::Passthrough;
    }
    if in_channels == 1 {
        return Mix::MonoFronts {
            targets: front_channels(out_channels),
        };
    }
    // Folding down to mono/stereo is the case that needs real coefficients;
    // everything else (upmix, 7.1 into a 5.1 device) stays positional.
    if out_channels < in_channels
        && let Some(rows) = downmix_rows(in_roles, out_channels)
    {
        return Mix::Matrix { in_channels, rows };
    }
    Mix::Positional
}

/// Map interleaved `in_channels` frames to `out_channels`, appending to `out`.
///
/// `in_channels` comes from the decoder per chunk; when it disagrees with the
/// layout `mix` was built from (it should not), the mapping falls back to a
/// positional copy rather than reading the frame at the wrong stride.
fn map_channels(
    mix: &Mix,
    input: &[f32],
    in_channels: usize,
    out_channels: usize,
    out: &mut Vec<f32>,
) {
    if in_channels == 0 {
        return;
    }
    let frames = input.len() / in_channels;
    match mix {
        Mix::Passthrough if in_channels == out_channels => out.extend_from_slice(input),
        Mix::MonoFronts { targets } if in_channels == 1 => {
            out.reserve(frames * out_channels);
            for &s in input {
                let base = out.len();
                out.resize(base + out_channels, 0.0);
                for &t in targets {
                    out[base + t] = s;
                }
            }
        }
        Mix::Matrix {
            in_channels: n,
            rows,
        } if *n == in_channels => {
            out.reserve(frames * out_channels);
            for f in 0..frames {
                let frame = &input[f * in_channels..(f + 1) * in_channels];
                for row in rows.iter() {
                    let mut acc = 0.0;
                    for (s, c) in frame.iter().zip(row) {
                        acc += s * c;
                    }
                    out.push(acc);
                }
            }
        }
        // Positional, and the mismatch fallbacks.
        _ => {
            for f in 0..frames {
                let frame = &input[f * in_channels..(f + 1) * in_channels];
                for c in 0..out_channels {
                    out.push(frame.get(c).copied().unwrap_or(0.0));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, Resampler, build_mix, map_channels};
    use crate::channels::{ChannelRole, canonical_roles};

    /// Map `input` through the mapping `in_roles`→`out_channels` resolves to.
    fn map(in_roles: &[ChannelRole], out_channels: usize, input: &[f32]) -> Vec<f32> {
        let mix = build_mix(in_roles, out_channels);
        let mut out = Vec::new();
        map_channels(&mix, input, in_roles.len(), out_channels, &mut out);
        out
    }

    #[test]
    fn mono_to_stereo_duplicates() {
        assert_eq!(
            map(&canonical_roles(1), 2, &[0.5, -0.5]),
            vec![0.5, 0.5, -0.5, -0.5]
        );
    }

    #[test]
    fn mono_to_surround_plays_from_the_front_pair_only() {
        // Front L/R carry the signal; centre, LFE and both surrounds stay at 0
        // instead of putting a mono voice behind the listener.
        assert_eq!(
            map(&canonical_roles(1), 6, &[0.5, -0.5]),
            vec![0.5, 0.5, 0.0, 0.0, 0.0, 0.0, -0.5, -0.5, 0.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn stereo_to_mono_averages() {
        assert_eq!(
            map(&canonical_roles(2), 1, &[1.0, 0.0, 0.0, 1.0]),
            vec![0.5, 0.5]
        );
    }

    #[test]
    fn stereo_passes_through_untouched() {
        let input = [0.1, -0.2, 0.3, -0.4];
        assert_eq!(map(&canonical_roles(2), 2, &input), input.to_vec());
    }

    // The bug this mapping exists to fix: a 5.1 frame folded to stereo used to
    // keep channels 0 and 1 and discard the rest, so anything mixed to the
    // centre — lead vocals, dialogue — vanished. Plant a signal that is present
    // *only* in the centre and check it survives the fold.
    #[test]
    fn a_centre_only_source_is_not_silent_in_stereo() {
        //        L    R    C    LFE  Ls   Rs
        let frame = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        let out = map(&canonical_roles(6), 2, &frame);
        assert_eq!(out.len(), 2);
        assert!(out[0] > 0.0, "centre lost from the left output");
        assert!(out[1] > 0.0, "centre lost from the right output");
        assert!((out[0] - out[1]).abs() < 1e-6, "centre must stay centred");
    }

    #[test]
    fn the_lfe_channel_is_dropped() {
        //        L    R    C    LFE  Ls   Rs
        let frame = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        assert_eq!(map(&canonical_roles(6), 2, &frame), vec![0.0, 0.0]);
    }

    #[test]
    fn surrounds_fold_to_their_own_side() {
        //         L    R    C    LFE  Ls   Rs
        let left = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let out = map(&canonical_roles(6), 2, &left);
        assert!(out[0] > 0.0 && out[1] == 0.0, "Ls leaked to the right");
    }

    #[test]
    fn a_full_scale_surround_frame_cannot_clip() {
        let frame = [1.0f32; 6];
        let out = map(&canonical_roles(6), 2, &frame);
        assert!(
            out.iter().all(|s| s.abs() <= 1.0 + 1e-6),
            "downmix overshot full scale: {out:?}"
        );
    }

    #[test]
    fn a_sparse_layout_maps_by_position_not_by_index() {
        // Three channels that are L / C / Rs, not the canonical L / R / C:
        // the centre belongs in both outputs and Rs only on the right.
        let roles = [
            ChannelRole::FrontLeft,
            ChannelRole::Center,
            ChannelRole::SurroundRight,
        ];
        let out = map(&roles, 2, &[0.0, 1.0, 0.0]);
        assert!(out[0] > 0.0 && out[1] > 0.0, "centre lost");
        let out = map(&roles, 2, &[0.0, 0.0, 1.0]);
        assert_eq!(out[0], 0.0, "Rs leaked to the left");
        assert!(out[1] > 0.0);
    }

    #[test]
    fn upmixing_keeps_the_source_channels_and_silences_the_rest() {
        // Stereo into a 5.1 device: no synthetic surround, just L and R.
        let out = map(&canonical_roles(2), 6, &[0.5, -0.5]);
        assert_eq!(out, vec![0.5, -0.5, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn an_unknown_layout_falls_back_to_a_positional_copy() {
        // 12 channels: channels::canonical_roles declines to guess, so the
        // mapping must still produce well-formed frames rather than panic.
        let out = map(&[], 2, &[0.0; 24]);
        assert!(out.is_empty(), "no layout, no frame stride to copy by");
        let mix = build_mix(&[], 2);
        let mut out = Vec::new();
        map_channels(&mix, &[1.0, 2.0, 3.0, 4.0], 4, 2, &mut out);
        assert_eq!(out, vec![1.0, 2.0]);
    }

    #[test]
    fn same_rate_passthrough_preserves_frame_count() {
        // Equal rates bypass the resampler: output frames track input exactly.
        let mut r = Resampler::new(48_000, 48_000, 1, &canonical_roles(1));
        let mut out = Vec::new();
        let input: Vec<f32> = (0..100).map(|i| i as f32).collect();
        r.process(&input, 1, &mut out);
        assert_eq!(out.len(), 100);
    }

    #[test]
    fn upsampling_produces_more_frames() {
        let mut r = Resampler::new(44_100, 48_000, 1, &canonical_roles(1));
        let mut out = Vec::new();
        // Feed several blocks so at least one full CHUNK is processed.
        let input = vec![0.0f32; 8192];
        r.process(&input, 1, &mut out);
        // ~48000/44100 as many output frames per consumed input frame.
        assert!(out.len() > 4000, "expected upsampling, got {}", out.len());
    }

    #[test]
    fn downsampling_produces_fewer_frames() {
        let mut r = Resampler::new(48_000, 24_000, 2, &canonical_roles(2));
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
        let mut r = Resampler::new(44_100, 48_000, 1, &canonical_roles(1));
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

    // The kernel swap this file went through replaced a windowed-sinc
    // interpolator with an FFT one, on the claim that the quality is the same.
    // These two tests are that claim, kept as a guard rather than a memory.
    #[test]
    fn the_fft_kernel_holds_the_sinc_kernel_s_quality() {
        use crate::bench::tone_sdr;
        // Bin-centred tones (see `bench`): off-bin ones measure the analysis
        // window's leakage skirt instead of the resampler.
        let bin = 48_000.0f32 / 32_768.0;
        for target in [1_000.0f32, 5_000.0, 10_000.0, 15_000.0, 19_000.0] {
            let freq = (target / bin).round() * bin;
            let (sinc_sdr, sinc_amp) = tone_sdr(Kind::Sinc, 44_100, 48_000, freq);
            let (fft_sdr, fft_amp) = tone_sdr(Kind::Fft, 44_100, 48_000, freq);
            // Both sit ~3 dB above the 136 dB analysis floor, i.e. neither's
            // distortion is reachable by this measurement; 120 dB is a floor
            // low enough that only a real regression trips it.
            assert!(
                fft_sdr > 120.0,
                "{freq:.0} Hz: fft distortion floor rose to {fft_sdr:.1} dB"
            );
            assert!(
                fft_sdr > sinc_sdr - 3.0,
                "{freq:.0} Hz: fft {fft_sdr:.1} dB fell behind sinc {sinc_sdr:.1} dB"
            );
            // Amplitude: the sinc path cuts at 0.95·Nyquist and loses ~1% by
            // 15 kHz, so the FFT path is allowed to be better but not worse.
            assert!(
                fft_amp > sinc_amp - 0.005,
                "{freq:.0} Hz: fft amplitude {fft_amp:.4} below sinc {sinc_amp:.4}"
            );
            assert!(
                (0.98..=1.02).contains(&fft_amp),
                "{freq:.0} Hz: fft amplitude {fft_amp:.4} off unity"
            );
        }
    }

    // Gapless needs more than the right frame *count*: the stream has to come
    // out where it went in. The FFT kernel lags by 559 frames, and with
    // `flush`'s exact-length trim an uncompensated lag silently eats the last
    // 12 ms of every track — precisely where a gapless transition happens.
    //
    // An impulse is the instrument for this, not a tone: a tone's correlation
    // repeats every cycle, so a 559-frame lag is indistinguishable from a
    // 7-frame one. The peak *amplitude* is checked alongside the position
    // because a position on its own cannot tell "the impulse is at frame 0"
    // from "the impulse was skipped past and frame 0 is the largest crumb
    // left" — which is exactly how an over-eager delay skip hides.
    #[test]
    fn an_impulse_comes_out_where_it_went_in() {
        for kind in [Kind::Sinc, Kind::Fft] {
            let (at, peak) = super::measured_delay(kind, super::head_delay_of(kind));
            assert!(
                at <= 1,
                "{kind:?}: an impulse at input frame 0 came out at output frame {at}"
            );
            assert!(
                peak > 0.5,
                "{kind:?}: the impulse arrived at frame {at} with only {peak:.3} of it left"
            );
        }
    }

    #[test]
    fn flush_is_a_noop_for_passthrough() {
        let mut r = Resampler::new(48_000, 48_000, 2, &canonical_roles(2));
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
        let mut r = Resampler::new(44_100, 48_000, 1, &canonical_roles(1));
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
