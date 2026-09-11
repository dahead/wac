//! Quantization harness for the integer output path, run on demand:
//!
//! ```text
//! cargo test --release -p audio -- --ignored --nocapture dither_response
//! ```
//!
//! Everything here pushes tones through [`fill`] — the production output
//! callback, not a model of it — with [`Shared::dither`] set either way, and
//! reads the device's own `i16` samples back. So what it measures is what the
//! device gets.
//!
//! Three instruments, each validated against a planted truth before it is
//! believed (`the_*_reader_*` tests below), because every number here is a
//! claim about something inaudibly small:
//!
//! * [`magnitude_at`] — the amplitude in one exact DFT bin. Reads the tone
//!   itself, and each of its harmonics.
//! * [`error_rms`] — output minus input. The whole quantization error, which is
//!   the only thing dither is allowed to change.
//! * [`thd_db`] — harmonic sum over fundamental, built on the first.
//!
//! The window is a whole number of cycles, so a tone and all its harmonics land
//! on bin centres and nothing leaks between them.

use super::{OutSample, Tpdf, fill};
use crate::shared::{RELAXED, Shared};

/// The rate the tones are generated at. Nothing here is rate-dependent — a
/// quantizer has no memory — but the harness opens a real [`Shared`].
const FS: u32 = 48_000;

/// One 16-bit step in the mixer's full-scale units.
const LSB: f32 = <i16 as OutSample>::DITHER_LSB;

/// Window length, and the tone's cycles within it. 997 is prime, so no harmonic
/// of the tone folds back onto the fundamental's bin and inflates it.
const N: usize = 1 << 16;
const CYCLES: usize = 997;

/// Harmonics summed into [`thd_db`]. The ninth at 997 cycles is still well
/// under the Nyquist bin (`N / 2`).
const HARMONICS: std::ops::RangeInclusive<usize> = 2..=9;

/// `amp * sin`, `N` samples, [`CYCLES`] whole cycles of it. Generated in `f64`
/// so the tone itself is not the thing being measured.
fn tone(amp: f32) -> Vec<f32> {
    let w = std::f64::consts::TAU * CYCLES as f64 / N as f64;
    (0..N)
        .map(|i| (f64::from(amp) * (w * i as f64).sin()) as f32)
        .collect()
}

/// Push `signal` through the production output callback as a mono stream and
/// return what the `i16` device received, back in full-scale units.
///
/// Chunked at a plausible period size, with one [`Tpdf`] across the whole run —
/// exactly how [`super::build_stream`] holds it, so a dither sequence that
/// restarted per callback would show up here.
fn through_output(signal: &[f32], dither: bool) -> Vec<f32> {
    through_output_as::<i16, _>(signal, dither, |s| f32::from(s) * LSB)
}

/// The same, for any output format: `back` returns the device's sample to
/// full-scale units so it can be compared against what went in.
fn through_output_as<T: OutSample + Copy, F: Fn(T) -> f32>(
    signal: &[f32],
    dither: bool,
    back: F,
) -> Vec<f32> {
    let shared = Shared::new(FS, 1);
    shared.active.store(true, RELAXED);
    shared.played_frames.store(1, RELAXED);
    shared.set_master_gain(1.0);
    shared.set_master_ramp(1.0, 0);
    shared.dither.store(dither, RELAXED);

    let mut tpdf = Tpdf::new();
    let mut staging = Vec::new();
    let mut data = [T::from_f32(0.0); 512];
    let mut out = Vec::with_capacity(signal.len());
    for chunk in signal.chunks(data.len()) {
        assert_eq!(shared.buffer.push(chunk), chunk.len(), "ring too small");
        let slot = &mut data[..chunk.len()];
        fill(slot, &shared, 1, &mut staging, &mut tpdf);
        out.extend(slot.iter().map(|s| back(*s)));
    }
    out
}

/// Amplitude of the sinusoid in the bin `cycles` cycles per window wide.
///
/// Accumulated in `f64`: the quantities of interest here run down to 1e-5 of
/// full scale, and 65 536 `f32` additions would not hold them.
fn magnitude_at(x: &[f32], cycles: usize) -> f32 {
    let w = std::f64::consts::TAU * cycles as f64 / x.len() as f64;
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, v) in x.iter().enumerate() {
        let p = w * i as f64;
        re += f64::from(*v) * p.cos();
        im += f64::from(*v) * p.sin();
    }
    (2.0 / x.len() as f64 * re.hypot(im)) as f32
}

/// Root-mean-square of `out - reference`: the error the quantizer added, and
/// nothing else. Both are in full-scale units, so the result is comparable
/// against [`LSB`] directly.
fn error_rms(out: &[f32], reference: &[f32]) -> f32 {
    let sum: f64 = out
        .iter()
        .zip(reference)
        .map(|(o, r)| {
            let e = f64::from(*o) - f64::from(*r);
            e * e
        })
        .sum();
    (sum / out.len() as f64).sqrt() as f32
}

/// Harmonic sum over fundamental, in dB. `-inf` when the harmonics are gone.
fn thd_db(out: &[f32]) -> f32 {
    let fundamental = magnitude_at(out, CYCLES);
    let harmonics: f32 = HARMONICS
        .map(|h| magnitude_at(out, h * CYCLES).powi(2))
        .sum::<f32>()
        .sqrt();
    db(harmonics / fundamental)
}

fn db(ratio: f32) -> f32 {
    20.0 * ratio.log10()
}

// --- Validating the instruments -------------------------------------------
//
// A dithered tone below the LSB is exactly the kind of result a broken reader
// invents, so each reader is first shown a truth that is definitely there.

#[test]
fn the_bin_reader_finds_a_planted_tone_and_nothing_beside_it() {
    let x = tone(0.25);
    let got = magnitude_at(&x, CYCLES);
    assert!(
        (got - 0.25).abs() < 1e-4,
        "a planted 0.25 amplitude read as {got:.6}"
    );
    // The neighbouring bin holds nothing, and must say so: a whole number of
    // cycles is what keeps the tone from leaking into it.
    let beside = magnitude_at(&x, CYCLES + 1);
    assert!(beside < 1e-6, "an empty bin read as {beside:.2e}");
}

#[test]
fn the_error_reader_registers_an_error_it_was_handed() {
    let x = tone(0.25);
    let shifted: Vec<f32> = x.iter().map(|v| v + 0.5 * LSB).collect();
    let got = error_rms(&shifted, &x);
    assert!(
        (got - 0.5 * LSB).abs() < 1e-9,
        "a planted half-LSB offset read as {:.3} LSB",
        got / LSB
    );
    assert_eq!(error_rms(&x, &x), 0.0, "no error must read as none");
}

#[test]
fn the_thd_reader_registers_a_planted_harmonic() {
    let w = std::f64::consts::TAU * CYCLES as f64 / N as f64;
    // A fundamental with a third harmonic at exactly -40 dB under it.
    let x: Vec<f32> = (0..N)
        .map(|i| {
            let p = w * i as f64;
            (0.25 * p.sin() + 0.25 * 0.01 * (3.0 * p).sin()) as f32
        })
        .collect();
    let got = thd_db(&x);
    assert!(
        (got + 40.0).abs() < 0.1,
        "a planted -40 dB harmonic read as {got:.2} dB"
    );
}

// --- What dither does ------------------------------------------------------

#[test]
fn rounding_alone_swallows_a_tone_below_the_lsb() {
    // The fault, definitely present: 0.3 LSB never reaches the rounding
    // threshold, so every sample is zero and the tone is simply gone.
    let out = through_output(&tone(0.3 * LSB), false);
    assert!(
        out.iter().all(|s| *s == 0.0),
        "a sub-LSB tone survived rounding; the premise of this test is wrong"
    );
}

#[test]
fn dither_carries_a_tone_below_the_lsb() {
    let amp = 0.3 * LSB;
    let out = through_output(&tone(amp), true);
    let got = magnitude_at(&out, CYCLES);
    assert!(
        db(got / amp).abs() < 0.5,
        "a 0.3 LSB tone came back {:+.2} dB off ({got:.3e} vs {amp:.3e})",
        db(got / amp)
    );
}

#[test]
fn dither_replaces_harmonic_distortion_with_noise() {
    // One LSB, where rounding is at its worst: the tone is coarse enough to
    // survive but has only three codes to do it with. Measured -12.2 dB of
    // harmonics without dither and -38.2 dB with, so both bounds below sit
    // some 6 dB clear of the reading they guard.
    let signal = tone(LSB);
    let plain = thd_db(&through_output(&signal, false));
    let dithered = thd_db(&through_output(&signal, true));
    assert!(
        plain > -20.0,
        "rounding a 1-LSB tone should distort grossly; read {plain:.1} dB"
    );
    assert!(
        dithered < plain - 20.0,
        "dither left {dithered:.1} dB of harmonics against {plain:.1} dB without"
    );
}

#[test]
fn dither_costs_the_4_77_db_it_is_supposed_to() {
    // Error power: q²/12 rounding alone, q²/12 + q²/6 = q²/4 with TPDF on top.
    // Three times the power, 4.77 dB, and no other number is acceptable — a
    // wrong dither amplitude would show up here as nothing else.
    let signal = tone(0.25);
    let plain = error_rms(&through_output(&signal, false), &signal);
    let dithered = error_rms(&through_output(&signal, true), &signal);
    let cost = db(dithered / plain);
    assert!(
        (cost - 4.77).abs() < 0.2,
        "dither cost {cost:.2} dB, not 4.77 ({:.3} LSB rms against {:.3})",
        dithered / LSB,
        plain / LSB
    );
    assert!(
        (plain / LSB - 1.0 / 12f32.sqrt()).abs() < 0.01,
        "rounding error read {:.4} LSB rms, not q/sqrt(12)",
        plain / LSB
    );
}

#[test]
fn the_switch_leaves_the_samples_exactly_as_they_were() {
    let signal = tone(0.25);
    assert_eq!(
        through_output(&signal, false),
        signal
            .iter()
            .map(|v| f32::from(i16::from_f32(*v)) * LSB)
            .collect::<Vec<_>>(),
        "dither off must be plain round-to-nearest, bit for bit"
    );
}

#[test]
fn a_float_device_is_never_dithered() {
    // `LSB == 0.0` on the f32 path, so the flag cannot reach it: a float device
    // gets the mixer's samples unaltered whatever the preference says.
    let shared = Shared::new(FS, 1);
    shared.active.store(true, RELAXED);
    shared.played_frames.store(1, RELAXED);
    shared.set_master_gain(1.0);
    shared.set_master_ramp(1.0, 0);
    shared.dither.store(true, RELAXED);
    let signal: Vec<f32> = tone(0.25)[..256].to_vec();
    shared.buffer.push(&signal);
    let mut data = [0.0f32; 256];
    fill(&mut data, &shared, 1, &mut Vec::new(), &mut Tpdf::new());
    assert_eq!(data.to_vec(), signal);
}

#[test]
fn the_unsigned_path_is_dithered_the_same_way() {
    // u16 is i16 at unsigned mid-scale and shares its LSB, so the same input
    // and the same dither sequence must land on the same codes.
    let signal = tone(0.25);
    let signed = through_output(&signal, true);
    let unsigned: Vec<f32> = {
        let shared = Shared::new(FS, 1);
        shared.active.store(true, RELAXED);
        shared.played_frames.store(1, RELAXED);
        shared.set_master_gain(1.0);
        shared.set_master_ramp(1.0, 0);
        shared.dither.store(true, RELAXED);
        let mut tpdf = Tpdf::new();
        let mut staging = Vec::new();
        let mut data = [0u16; 512];
        let mut out = Vec::with_capacity(signal.len());
        for chunk in signal.chunks(data.len()) {
            shared.buffer.push(chunk);
            let slot = &mut data[..chunk.len()];
            fill(slot, &shared, 1, &mut staging, &mut tpdf);
            out.extend(slot.iter().map(|s| (i32::from(*s) - 32_768) as f32 * LSB));
        }
        out
    };
    assert_eq!(signed, unsigned);
}

// --- The deeper formats, for a device opened directly ---

#[test]
fn a_32_bit_device_gets_the_mixer_s_full_precision() {
    let signal = tone(0.25);
    let out = through_output_as::<i32, _>(&signal, true, |s| (f64::from(s) / 2f64.powi(31)) as f32);
    let err = error_rms(&out, &signal);
    // One 32-bit step is 4.7e-10 of full scale; the error must be inside half
    // of one, which is 1400 times smaller than a 16-bit step.
    assert!(
        err < 2.4e-10,
        "32-bit output lost {:.2e} of full scale ({:.4} of a 16-bit LSB)",
        err,
        err / LSB
    );
}

#[test]
fn a_24_bit_device_lands_inside_one_of_its_own_steps() {
    let signal = tone(0.25);
    let out = through_output_as::<cpal::I24, _>(&signal, true, |s| {
        (f64::from(s.inner()) / 8_388_608.0) as f32
    });
    let step = 1.0 / 8_388_608.0;
    let err = error_rms(&out, &signal);
    assert!(
        err < step,
        "24-bit output erred {:.2e}, more than its own step {step:.2e}",
        err
    );
}

#[test]
fn the_deep_formats_are_never_dithered() {
    // The switch cannot reach them: `DITHER_LSB` is zero for both, so the
    // output is identical with dither asked for and refused. If it were not,
    // these would differ in the last bit on nearly every sample.
    let signal = tone(0.25);
    let to_i32 = |s: i32| (f64::from(s) / 2f64.powi(31)) as f32;
    assert_eq!(
        through_output_as::<i32, _>(&signal, true, to_i32),
        through_output_as::<i32, _>(&signal, false, to_i32),
    );
    let to_i24 = |s: cpal::I24| (f64::from(s.inner()) / 8_388_608.0) as f32;
    assert_eq!(
        through_output_as::<cpal::I24, _>(&signal, true, to_i24),
        through_output_as::<cpal::I24, _>(&signal, false, to_i24),
    );
}

#[test]
fn the_deep_formats_saturate_at_full_scale() {
    assert_eq!(i32::from_f32(1.0), i32::MAX);
    assert_eq!(i32::from_f32(-1.0), i32::MIN);
    assert_eq!(i32::from_f32(9.5), i32::MAX, "past full scale, guard off");
    assert_eq!(cpal::I24::from_f32(1.0).inner(), 8_388_607);
    assert_eq!(cpal::I24::from_f32(-1.0).inner(), -8_388_608);
    assert_eq!(cpal::I24::from_f32(-9.5).inner(), -8_388_608);
}

/// What the dither costs the realtime callback, which is the only place it
/// runs. Best-of, like [`crate::bench`]: the best time rejects scheduler noise
/// that a mean would fold into the result.
#[test]
#[ignore = "measurement report, printed rather than asserted"]
fn dither_cost() {
    use std::time::Instant;

    let signal = tone(0.25);
    let mut best = [std::time::Duration::MAX; 2];
    for _ in 0..20 {
        for (i, on) in [false, true].into_iter().enumerate() {
            let t = Instant::now();
            std::hint::black_box(through_output(&signal, on));
            best[i] = best[i].min(t.elapsed());
        }
    }
    let ns = |d: std::time::Duration| d.as_secs_f64() * 1e9 / N as f64;
    let (off, on) = (ns(best[0]), ns(best[1]));
    // A period at 48 kHz stereo, the size this machine's device actually asks
    // for — what the added cost has to be read against.
    let period_samples = 512.0 * 2.0;
    println!("\n=== cost of dither in the output callback ===");
    println!("rounding only   {off:6.2} ns/sample");
    println!("with TPDF       {on:6.2} ns/sample   (+{:.2})", on - off);
    println!(
        "added per 512-frame stereo period: {:.1} us of the 10.7 ms it has",
        (on - off) * period_samples / 1000.0
    );
}

/// What the switch actually buys and costs, across the levels where it matters:
/// the tone's own amplitude, the harmonics rounding leaves behind, and the
/// error power each way.
#[test]
#[ignore = "measurement report, printed rather than asserted"]
fn dither_response() {
    println!(
        "\n=== 16-bit output, {FS} Hz, {} Hz tone ===",
        FS as usize * CYCLES / N
    );
    println!(
        "{:>12}{:>12}{:>12}{:>12}{:>12}{:>12}",
        "level", "amp off", "amp on", "THD off", "THD on", "err on/off"
    );
    for amp_lsb in [0.3f32, 1.0, 4.0, 32.0, 1024.0, 8192.0] {
        let amp = amp_lsb * LSB;
        let signal = tone(amp);
        let plain = through_output(&signal, false);
        let dithered = through_output(&signal, true);
        let level = db(amp);
        let got_off = db(magnitude_at(&plain, CYCLES) / amp);
        let got_on = db(magnitude_at(&dithered, CYCLES) / amp);
        let cost = db(error_rms(&dithered, &signal) / error_rms(&plain, &signal));
        println!(
            "{level:>9.1} dB{got_off:>9.2} dB{got_on:>9.2} dB{:>9.1} dB{:>9.1} dB{cost:>9.2} dB",
            thd_db(&plain),
            thd_db(&dithered),
        );
    }
    println!("\nlevel = tone amplitude in dBFS; amp = delivered level, relative to the");
    println!("tone; THD = harmonics 2..9 under the fundamental; err = total quantization");
    println!("error, dithered against not.");
    println!(
        "\nTwo columns to read carefully. THD off is undefined (NaN) on the first row:\n\
         rounding delivered no fundamental at all to refer the harmonics to. And from\n\
         -30 dBFS up, THD on is no longer reading harmonics — there are none left — but\n\
         the dither noise that now sits in those bins, which is why it prints above the\n\
         column beside it while the error column has settled on its 4.77 dB."
    );
}
