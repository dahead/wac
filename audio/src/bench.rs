//! Timing harness for the production path, run on demand:
//!
//! ```text
//! cargo test --release -p audio -- --ignored --nocapture bench
//! ```
//!
//! These are `#[ignore]`d tests rather than `#[bench]`es so they need no
//! nightly and no benchmark dependency, and they live inside the crate so they
//! can reach the private stages. Each reports a real-time factor (RTF): how
//! many seconds of audio one second of CPU produces. RTF is the number that
//! matters here — a stage at 1000× costs 0.1% of a core at playback speed.
//!
//! Numbers are only comparable within one machine and one run; the point is the
//! before/after of a change, never the absolute value.

use std::time::{Duration, Instant};

use crate::channels::canonical_roles;
use crate::decode::Decoder;
use crate::eq;
use crate::resample::{Kind, Resampler};

/// Run `f` until it has taken at least `MIN_RUN`, after a warm-up, and report
/// the best per-iteration time. Best-of rejects scheduler noise, which a mean
/// would fold into the result.
fn time_best(label: &str, audio_secs_per_iter: f64, mut f: impl FnMut()) {
    // Long enough to average out scheduler noise; `BENCH_MS` raises it when a
    // run is being handed to a profiler, which needs far more samples.
    let min_run = std::env::var("BENCH_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(Duration::from_millis(400), Duration::from_millis);
    for _ in 0..3 {
        f();
    }
    let start = Instant::now();
    let mut iters = 0u32;
    let mut best = Duration::MAX;
    while start.elapsed() < min_run {
        let t = Instant::now();
        f();
        best = best.min(t.elapsed());
        iters += 1;
    }
    let rtf = audio_secs_per_iter / best.as_secs_f64();
    println!(
        "{label:<38} {:>9.3} ms/iter  {rtf:>8.0}x realtime  ({iters} iters)",
        best.as_secs_f64() * 1000.0
    );
}

/// A 10-second stereo sine at `rate`, interleaved — the shape the decoder hands
/// the resampler, and real signal rather than silence (a denormal-friendly zero
/// buffer can measure faster than anything a real track produces).
fn stereo_sine(rate: u32, secs: f64) -> Vec<f32> {
    let frames = (rate as f64 * secs) as usize;
    let mut v = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / rate as f32;
        v.push((2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.5);
        v.push((2.0 * std::f32::consts::PI * 660.0 * t).sin() * 0.5);
    }
    v
}

/// Feed the resampler in decoder-sized chunks, as the controller does, rather
/// than one 10-second slab — the per-chunk plumbing is part of what is measured.
fn run_resampler(r: &mut Resampler, input: &[f32], chunk_frames: usize, out: &mut Vec<f32>) {
    out.clear();
    for chunk in input.chunks(chunk_frames * 2) {
        r.process(chunk, 2, out);
        out.clear(); // the mixer consumes it; keep the allocation, drop the data
    }
}

const SECS: f64 = 10.0;
/// ~26 ms of 44.1 kHz audio: a typical symphonia MP3 packet run.
const DECODE_CHUNK: usize = 1152;

#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_resample_44_to_48() {
    for kind in [Kind::Sinc, Kind::Fft] {
        let input = stereo_sine(44_100, SECS);
        let mut out = Vec::new();
        let mut r = Resampler::with_kind(44_100, 48_000, 2, &canonical_roles(2), kind);
        time_best(
            &format!("resample 44.1k->48k stereo {kind:?}"),
            SECS,
            || run_resampler(&mut r, &input, DECODE_CHUNK, &mut out),
        );
    }
}

#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_resample_48_to_44() {
    for kind in [Kind::Sinc, Kind::Fft] {
        let input = stereo_sine(48_000, SECS);
        let mut out = Vec::new();
        let mut r = Resampler::with_kind(48_000, 44_100, 2, &canonical_roles(2), kind);
        time_best(
            &format!("resample 48k->44.1k stereo {kind:?}"),
            SECS,
            || run_resampler(&mut r, &input, DECODE_CHUNK, &mut out),
        );
    }
}

#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_resample_passthrough() {
    let input = stereo_sine(48_000, SECS);
    let mut out = Vec::new();
    let mut r = Resampler::new(48_000, 48_000, 2, &canonical_roles(2));
    time_best("resample passthrough (same rate)", SECS, || {
        run_resampler(&mut r, &input, DECODE_CHUNK, &mut out)
    });
}

#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_eq() {
    let mut block = stereo_sine(48_000, SECS);
    let mut e = eq::Eq::new(48_000, 2);
    e.set_enabled(true);
    e.set_gains(&[6.0, -3.0, 0.0, 3.0, 0.0, -6.0, 0.0, 2.0, 0.0, -2.0]);
    time_best("eq 10-band stereo", SECS, || e.process(&mut block));
}

/// The real pipeline, end to end, on the bundled demo track: decode → channel
/// map → resample. Establishes what share of the production cost each stage
/// actually owns — the resampler is only worth attacking if it dominates.
fn decode_demo(resample_to: Option<u32>) -> (f64, impl FnMut()) {
    // Anchored to the crate, not the current directory: these run both under
    // `cargo test` (cwd = the crate) and straight from the test binary under a
    // profiler (cwd = wherever the profiler was started).
    let owned = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/demo.mp3");
    let path: &'static std::path::Path = Box::leak(owned.into_boxed_path());
    let dec = crate::decode::Decoder::open(path).expect("open demo");
    let secs = dec.total_secs;
    let (rate, ch) = (dec.sample_rate, dec.channels);
    let mut out = Vec::new();
    let mut dec = Some(dec);
    let f = move || {
        // Re-open per iteration: seeking back would measure the seek, not the
        // decode. The open cost is amortized over a full track.
        let mut d = dec
            .take()
            .unwrap_or_else(|| Decoder::open(path).expect("reopen"));
        d.seek(0.0);
        let mut r = resample_to.map(|to| Resampler::new(rate, to, 2, &canonical_roles(ch)));
        while let Some(chunk) = d.next_chunk() {
            match r.as_mut() {
                Some(r) => {
                    r.process(chunk, ch, &mut out);
                    out.clear();
                }
                None => {
                    std::hint::black_box(chunk[0]);
                }
            }
        }
        dec = Some(d);
    };
    (secs, f)
}

#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_decode_only() {
    let (secs, f) = decode_demo(None);
    time_best("decode mp3 (demo track)", secs, f);
}

#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_decode_and_resample() {
    let (secs, f) = decode_demo(Some(48_000));
    time_best("decode mp3 + resample to 48k", secs, f);
}

// ---------------------------------------------------------------------------
// Quality: the FFT kernel is only worth its 6× speed if it is not audibly
// worse. Measured, not assumed — a pure tone through the resampler, then the
// spectrum of the result: everything that is not the tone is the resampler's
// own distortion and aliasing.
// ---------------------------------------------------------------------------

/// Resample a `freq` tone from `in_rate` to `out_rate` with `kind` and return
/// (signal-to-distortion dB, output amplitude). The measurement window skips
/// the filter's start-up and never reaches the end, so only steady state is
/// judged.
pub(crate) fn tone_sdr(kind: Kind, in_rate: u32, out_rate: u32, freq: f32) -> (f64, f32) {
    use rustfft::{FftPlanner, num_complex::Complex};

    let in_frames = in_rate as usize * 2; // 2 s
    // Phase wrapped in f64. Generating this as `(2π·f·i/rate) as f32` puts a
    // ~238,000-radian argument through an f32 sine at 19 kHz, whose rounding
    // error alone lands around 47 dB — the instrument would then measure itself
    // and report the same floor for every kernel. It did, until this was fixed.
    let step = std::f64::consts::TAU * freq as f64 / in_rate as f64;
    let mut phase = 0.0f64;
    let input: Vec<f32> = (0..in_frames)
        .map(|_| {
            let s = phase.sin() as f32;
            phase = (phase + step) % std::f64::consts::TAU;
            s
        })
        .collect();
    let mut r = Resampler::with_kind(in_rate, out_rate, 1, &canonical_roles(1), kind);
    let mut out = Vec::new();
    r.process(&input, 1, &mut out);

    const N: usize = 32_768;
    let start = out.len() / 2 - N / 2;
    // Blackman-Harris: the tone is not bin-centred, and a rectangular window's
    // leakage skirt would swamp the very distortion being measured.
    let mut buf: Vec<Complex<f32>> = (0..N)
        .map(|i| {
            let t = i as f32 / N as f32;
            let w = 0.35875 - 0.48829 * (2.0 * std::f32::consts::PI * t).cos()
                + 0.14128 * (4.0 * std::f32::consts::PI * t).cos()
                - 0.01168 * (6.0 * std::f32::consts::PI * t).cos();
            Complex::new(out[start + i] * w, 0.0)
        })
        .collect();
    FftPlanner::new().plan_fft_forward(N).process(&mut buf);

    let half = N / 2;
    let mag: Vec<f64> = buf[..half].iter().map(|c| c.norm() as f64).collect();
    let peak_bin = (1..half)
        .max_by(|&a, &b| mag[a].total_cmp(&mag[b]))
        .unwrap();
    // The window spreads one tone over a handful of bins, and its sidelobe
    // skirt (~-92 dB peak) reaches further. At ±4 bins that skirt *is* the
    // measurement floor — both kernels then read exactly 87.8 dB, which is the
    // window, not them. ±48 bins (0.07% of the spectrum) puts the skirt inside
    // the excluded region and lets the real distortion show.
    let lobe = 48;
    let mut sig = 0.0;
    let mut noise = 0.0;
    for (b, &m) in mag.iter().enumerate().skip(1) {
        if b.abs_diff(peak_bin) <= lobe {
            sig += m * m;
        } else {
            noise += m * m;
        }
    }
    let sdr = 10.0 * (sig / noise.max(1e-30)).log10();
    let amp = out[start..start + N]
        .iter()
        .fold(0.0f32, |m, s| m.max(s.abs()));
    (sdr, amp)
}

#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_resample_quality() {
    println!(
        "{:<12} {:>11} {:>11} {:>11} {:>9} {:>9}",
        "tone", "floor", "Sinc SDR", "Fft SDR", "Sinc amp", "Fft amp"
    );
    // Bin-centred on the 32k-point analysis at the output rate: an off-bin tone
    // leaks into its neighbours and the leakage, not the resampler, sets the
    // floor (104 dB above; 137 dB on the one frequency that happened to land on
    // a bin). Centring every tone keeps the floor low enough to see the kernels.
    let bin = 48_000.0f32 / 32_768.0;
    for target in [100.0f32, 1_000.0, 5_000.0, 10_000.0, 15_000.0, 19_000.0] {
        let freq = (target / bin).round() * bin;
        // The control: the same tone through the same FFT analysis with the
        // resampler bypassed. Anything the two kernels score near this number
        // is the measurement's limit, not theirs.
        let (floor, _) = tone_sdr(Kind::Fft, 48_000, 48_000, freq);
        let (s_sdr, s_amp) = tone_sdr(Kind::Sinc, 44_100, 48_000, freq);
        let (f_sdr, f_amp) = tone_sdr(Kind::Fft, 44_100, 48_000, freq);
        println!(
            "{freq:>9.0} Hz {floor:>8.1} dB {s_sdr:>8.1} dB {f_sdr:>8.1} dB {s_amp:>9.4} {f_amp:>9.4}"
        );
    }
    println!(
        "(SDR = tone power / everything else; 'floor' is the same measurement without resampling)"
    );
}

/// Where an input impulse comes out. A kernel with an uncompensated delay puts
/// it late, which for `flush`'s exact-length trim means the end of every track
/// is left inside the resampler — the gapless bug in a different shape.
#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_resample_delay() {
    let (sinc_says, fft_says) = crate::resample::reported_delays(44_100, 48_000);
    for (kind, says) in [(Kind::Sinc, sinc_says), (Kind::Fft, fft_says)] {
        let (at, peak) = crate::resample::measured_delay(kind, 0);
        println!("{kind:?}: head_delay {says}; impulse lands at frame {at}, peak {peak:.3}");
    }
    for kind in [Kind::Sinc, Kind::Fft] {
        let mut input = vec![0.0f32; 8192];
        input[0] = 1.0;
        let mut r =
            Resampler::with_kind(kind_rate().0, kind_rate().1, 1, &canonical_roles(1), kind);
        let mut out = Vec::new();
        r.process(&input, 1, &mut out);
        let peak = (0..out.len())
            .max_by(|&a, &b| out[a].abs().total_cmp(&out[b].abs()))
            .unwrap();
        println!(
            "{kind:?}: impulse at input 0 emerges at output frame {peak} (expected ~0 if the \
             kernel compensates its own delay)"
        );
    }
}

fn kind_rate() -> (u32, u32) {
    (44_100, 48_000)
}

/// Where the resampled stream departs from an ideal tone, reported per region.
/// Tells apart a real misalignment (error everywhere) from the unavoidable
/// end-of-stream taper (error only in the last frames).
#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_resample_alignment_error() {
    for kind in [Kind::Sinc, Kind::Fft] {
        let in_frames = 5000usize;
        let freq = 1000.0f64;
        let mut r = Resampler::with_kind(44_100, 48_000, 1, &canonical_roles(1), kind);
        let input: Vec<f32> = (0..in_frames)
            .map(|i| (std::f64::consts::TAU * freq * i as f64 / 44_100.0).sin() as f32)
            .collect();
        let mut out = Vec::new();
        r.process(&input, 1, &mut out);
        r.flush(&mut out);
        let err = |lo: usize, hi: usize| {
            (lo..hi).fold(0.0f32, |m, i| {
                let want = (std::f64::consts::TAU * freq * i as f64 / 48_000.0).sin() as f32;
                m.max((out[i] - want).abs())
            })
        };
        let n = out.len();
        println!(
            "{kind:?}: {n} frames  head(0..64) {:.4}  middle {:.4}  last 128 {:.4}  last 16 {:.4}",
            err(0, 64),
            err(64, n - 128),
            err(n - 128, n),
            err(n - 16, n),
        );
    }
}

/// The mixer's hand-off buffer. Every produced sample passes through it twice —
/// in from the resampler, out to the EQ/DSP block — so the structure it is made
/// of is on the per-sample path, not beside it.
#[test]
#[ignore = "benchmark; run with --ignored --nocapture"]
fn bench_pending_buffer() {
    use std::collections::VecDeque;
    let block = 4096usize; // ~one production block, interleaved
    let chunk = 2048usize; // ~one resampled decoder chunk
    let src = vec![0.5f32; chunk];
    let rounds = 48_000 * 2 * SECS as usize / block;
    let secs = SECS;

    let mut q: VecDeque<f32> = VecDeque::new();
    let mut scratch: Vec<f32> = Vec::new();
    let mut tmp: Vec<f32> = Vec::new();
    time_best("pending VecDeque (extend/drain)", secs, || {
        for _ in 0..rounds {
            while q.len() < block {
                tmp.clear();
                tmp.extend_from_slice(&src);
                q.extend(tmp.drain(..));
            }
            scratch.clear();
            scratch.extend(q.drain(..));
        }
    });

    let mut v: Vec<f32> = Vec::new();
    let mut head = 0usize;
    time_best("pending Vec + read cursor", secs, || {
        for _ in 0..rounds {
            while v.len() - head < block {
                tmp.clear();
                tmp.extend_from_slice(&src);
                v.extend_from_slice(&tmp);
            }
            scratch.clear();
            scratch.extend_from_slice(&v[head..]);
            v.clear();
            head = 0;
        }
    });
}

/// What moving a slider costs the decoder thread. `Eq::set_gains` no longer
/// just rebuilds ten sets of coefficients: it solves for the band gains that
/// deliver the wanted response, then refines against the exact response. It
/// runs behind the `eq_dirty` flag, so at most once per controller poll —
/// never per buffer and never per sample.
#[test]
#[ignore = "benchmark; run with --ignored --nocapture bench"]
fn bench_eq_set_gains() {
    let mut eq = eq::Eq::new(48_000, 2);
    let mut gains = [0.0f32; eq::BANDS];
    let mut best = Duration::MAX;
    let (start, mut iters) = (Instant::now(), 0u32);
    while start.elapsed() < Duration::from_millis(400) {
        // Move a slider every pass: a repeated setting must not be measured as
        // if the work were cached, because nothing caches it.
        gains[iters as usize % eq::BANDS] = if iters % 2 == 0 { 12.0 } else { -12.0 };
        let t = Instant::now();
        eq.set_gains(&gains);
        best = best.min(t.elapsed());
        iters += 1;
    }
    let us = best.as_secs_f64() * 1e6;
    println!(
        "{:<38} {us:>9.1} us/solve  ({:.2}% of a core while dragging at 60 Hz)",
        "bench_eq_set_gains",
        us * 60.0 / 1e4
    );
}
