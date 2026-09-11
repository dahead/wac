//! Magnitude-response harness for the EQ, run on demand:
//!
//! ```text
//! cargo test --release -p audio -- --ignored --nocapture eq_response
//! ```
//!
//! Two instruments, deliberately independent:
//!
//! * [`probe_db`] pushes a real tone through [`Eq::process`] — the production
//!   entry point, not a model of it — and reads the steady-state level back.
//! * [`analytic_db`] evaluates `H(e^jw)` from the stored coefficients. Cheap
//!   enough for a 2000-point sweep, which the probe is not.
//!
//! The analytic one is trusted only where the probe agrees with it. That is
//! checked on every `cargo test` run (`probe_matches_the_analytic_response`),
//! and the report prints the two side by side so the agreement stays visible
//! in the output rather than living in a comment.

use super::{BANDS, Biquad, Eq, FREQS, Q, interaction_matrix};

/// Seconds of settling discarded before measuring, and seconds measured. The
/// slowest band (60 Hz at Q 1.41) decays in roughly 7.5 ms, so half a second
/// is some sixty time constants even with ten filters in series.
const WINDOW_SECS: f32 = 0.5;

/// The coefficient set `Eq` builds for these slider values — solved, not raw,
/// so the analytic instrument reads exactly what `process` runs.
fn coeffs(fs: u32, sliders: &[f32; BANDS]) -> [Biquad; BANDS] {
    let mut eq = Eq::new(fs, 1);
    eq.set_gains(sliders);
    eq.bands
}

/// The per-band gains `Eq` solves for, behind those slider values.
fn solved(fs: u32, sliders: &[f32; BANDS]) -> [f32; BANDS] {
    Eq::new(fs, 1).solve_gains(sliders)
}

/// Steady-state gain at `f` in dB, measured by pushing a tone through
/// `Eq::process` and correlating input and output against the probe frequency.
/// The ratio of the two magnitudes cancels any window-edge leakage.
fn probe_db(fs: u32, sliders: &[f32; BANDS], f: f32) -> f32 {
    let mut eq = Eq::new(fs, 1);
    eq.set_enabled(true);
    eq.set_gains(sliders);

    let n = (fs as f32 * WINDOW_SECS) as usize;
    let w = 2.0 * std::f32::consts::PI * f / fs as f32;
    let reference: Vec<f32> = (0..2 * n).map(|i| (w * i as f32).cos()).collect();
    let mut out = reference.clone();
    eq.process(&mut out);

    let mag = |x: &[f32]| -> f64 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, s) in x.iter().enumerate() {
            let p = w as f64 * i as f64;
            re += *s as f64 * p.cos();
            im -= *s as f64 * p.sin();
        }
        (re * re + im * im).sqrt()
    };
    (20.0 * (mag(&out[n..]) / mag(&reference[n..])).log10()) as f32
}

/// Gain at `f` in dB, evaluated from the coefficients rather than measured.
fn analytic_db(bands: &[Biquad; BANDS], fs: u32, f: f32) -> f32 {
    bands
        .iter()
        .map(|b| b.response_db(fs as f32, f))
        .sum::<f32>()
}

/// Highest and lowest point of the response between `lo` and `hi`, swept on a
/// log grid: `(freq, dB)` of each.
fn extremes(bands: &[Biquad; BANDS], fs: u32, lo: f32, hi: f32) -> ((f32, f32), (f32, f32)) {
    const POINTS: usize = 2000;
    let (mut top, mut bottom) = ((lo, f32::MIN), (lo, f32::MAX));
    for i in 0..=POINTS {
        let f = lo * (hi / lo).powf(i as f32 / POINTS as f32);
        let db = analytic_db(bands, fs, f);
        if db > top.1 {
            top = (f, db);
        }
        if db < bottom.1 {
            bottom = (f, db);
        }
    }
    (top, bottom)
}

fn hz(f: f32) -> String {
    if f >= 1000.0 {
        format!("{}k", (f / 1000.0) as u32)
    } else {
        format!("{}", f as u32)
    }
}

fn header(fs: u32) {
    print!("{:<20}", "");
    for f in FREQS {
        print!("{:>7}", hz(f));
    }
    println!("      {:>5} Hz", fs);
}

/// Print both instruments at every band centre for one slider setting, plus the
/// swept extremes and the solved band gains, and return the worst
/// probe-vs-analytic disagreement.
fn line(label: &str, fs: u32, sliders: &[f32; BANDS]) -> f32 {
    let bands = coeffs(fs, sliders);
    let mut worst = 0.0f32;
    print!("{label:<20}");
    for f in FREQS {
        let (p, a) = (probe_db(fs, sliders, f), analytic_db(&bands, fs, f));
        worst = worst.max((p - a).abs());
        print!("{p:>7.1}");
    }
    let ((pf, pd), (df, dd)) = extremes(&bands, fs, 20.0, fs as f32 * 0.49);
    println!(
        "   swept {pd:+.1} dB at {} Hz / {dd:+.1} dB at {} Hz",
        pf as u32, df as u32
    );
    print!("{:<20}", "  solved band gains");
    for g in solved(fs, sliders) {
        print!("{g:>7.1}");
    }
    println!();
    worst
}

fn report(fs: u32) {
    let bw_oct = 2.0 / std::f32::consts::LN_2 * (1.0 / (2.0 * Q)).asinh();
    println!("\n=== EQ magnitude response, fs = {fs} Hz ===");
    println!("Q = {Q} for all ten bands = {bw_oct:.2} octave bandwidth (-3 dB).\n");

    println!("Neighbour spacing in octaves — how far apart the fixed centres sit:");
    for pair in FREQS.windows(2) {
        let oct = (pair[1] / pair[0]).log2();
        let flag = if oct < bw_oct / 2.0 {
            "  <-- closer than half a bandwidth"
        } else {
            ""
        };
        println!("  {:>5} -> {:<5} {oct:.2}{flag}", hz(pair[0]), hz(pair[1]));
    }

    println!("\n[0] raw interaction: dB delivered at each centre per dB asked of one band");
    header(fs);
    let (m, _) = interaction_matrix(fs as f32);
    for (b, centre) in FREQS.iter().enumerate() {
        print!("{:<20}", format!("  band {}", hz(*centre)));
        for row in m.iter() {
            print!("{:>7.3}", row[b]);
        }
        println!();
    }

    println!("\n[1] one slider at +12 dB: what is measured at every band centre (dB)");
    header(fs);
    let mut worst = 0.0f32;
    for (b, centre) in FREQS.iter().enumerate() {
        let mut sliders = [0.0f32; BANDS];
        sliders[b] = 12.0;
        worst = worst.max(line(&format!("  {} alone", hz(*centre)), fs, &sliders));
    }

    println!("\n[2] groups of sliders: what is measured at every band centre (dB)");
    header(fs);
    worst = worst.max(line("  all ten +12", fs, &[12.0; BANDS]));

    let mut top3 = [0.0f32; BANDS];
    top3[7] = 12.0;
    top3[8] = 12.0;
    top3[9] = 12.0;
    worst = worst.max(line("  12k+14k+16k +12", fs, &top3));

    let mut bottom2 = [0.0f32; BANDS];
    bottom2[0] = 12.0;
    bottom2[1] = 12.0;
    worst = worst.max(line("  60+170 +12", fs, &bottom2));
    let (_, dip) = extremes(&coeffs(fs, &bottom2), fs, FREQS[0], FREQS[1]);
    println!(
        "{:<20} between 60 and 170 Hz: {:+.1} dB at {} Hz",
        "", dip.1, dip.0 as u32
    );

    let mut cut3 = [0.0f32; BANDS];
    cut3[7] = -12.0;
    cut3[8] = -12.0;
    cut3[9] = -12.0;
    worst = worst.max(line("  12k+14k+16k -12", fs, &cut3));

    let mut smile = [0.0f32; BANDS];
    for (i, s) in smile.iter_mut().enumerate() {
        *s = [12.0, 8.0, 3.0, -2.0, -5.0, -5.0, -2.0, 4.0, 8.0, 12.0][i];
    }
    worst = worst.max(line("  smile curve", fs, &smile));

    println!("\nprobe vs analytic: worst disagreement {worst:.3} dB over this report");
}

/// Slider settings to check, as `(label, sliders, reachable)`. `reachable` is
/// false for a curve these filters cannot build at all: a ±12 dB sign change
/// every fifth of an octave across 12k/14k/16k would need band gains past any
/// sane ceiling, so the solve is asked only to stay bounded there, not exact.
fn settings() -> Vec<(String, [f32; BANDS], bool)> {
    let mut out = Vec::new();
    for b in 0..BANDS {
        for gain in [12.0f32, -12.0, 6.0] {
            let mut s = [0.0f32; BANDS];
            s[b] = gain;
            out.push((format!("{} alone at {gain:+}", hz(FREQS[b])), s, true));
        }
    }
    out.push(("all ten +12".into(), [12.0; BANDS], true));
    out.push(("all ten -12".into(), [-12.0; BANDS], true));
    let mut top3 = [0.0f32; BANDS];
    top3[7] = 12.0;
    top3[8] = 12.0;
    top3[9] = 12.0;
    out.push(("12k+14k+16k +12".into(), top3, true));
    let mut smile = [0.0f32; BANDS];
    for (i, s) in smile.iter_mut().enumerate() {
        *s = [12.0, 8.0, 3.0, -2.0, -5.0, -5.0, -2.0, 4.0, 8.0, 12.0][i];
    }
    out.push(("smile curve".into(), smile, true));
    let mut alternating = [0.0f32; BANDS];
    for (i, s) in alternating.iter_mut().enumerate() {
        *s = if i % 2 == 0 { 12.0 } else { -12.0 };
    }
    out.push(("alternating ±12".into(), alternating, false));
    out
}

#[test]
fn the_probe_reads_a_planted_boost() {
    let mut sliders = [0.0f32; BANDS];
    sliders[4] = 12.0; // 1 kHz
    let centre = probe_db(48_000, &sliders, FREQS[4]);
    assert!(
        (centre - 12.0).abs() < 0.2,
        "a planted +12 dB at 1 kHz read as {centre:+.2} dB"
    );
    let far = probe_db(48_000, &sliders, 60.0);
    assert!(
        far.abs() < 0.5,
        "a slider at 1 kHz moved 60 Hz by {far:+.2} dB"
    );
    let flat = probe_db(48_000, &[0.0; BANDS], 1000.0);
    assert!(flat.abs() < 0.05, "a flat EQ read {flat:+.2} dB");
}

#[test]
fn probe_matches_the_analytic_response() {
    let sliders = [12.0f32; BANDS]; // worst case: all ten interacting
    let bands = coeffs(48_000, &sliders);
    let mut worst = 0.0f32;
    for f in [
        40.0, 60.0, 170.0, 310.0, 600.0, 1000.0, 3000.0, 6000.0, 12000.0, 14000.0, 16000.0, 19000.0,
    ] {
        let d = (probe_db(48_000, &sliders, f) - analytic_db(&bands, 48_000, f)).abs();
        worst = worst.max(d);
    }
    assert!(worst < 0.1, "probe and analytic disagree by {worst:.3} dB");
}

/// The point of the solve: a slider reads as an instruction about the response
/// at its own centre, and every other slider's position does not change it.
#[test]
fn sliders_deliver_what_they_ask() {
    for fs in [44_100u32, 48_000] {
        for (label, sliders, reachable) in settings() {
            if !reachable {
                continue;
            }
            let bands = coeffs(fs, &sliders);
            for (i, wanted) in sliders.iter().enumerate() {
                let got = analytic_db(&bands, fs, FREQS[i]);
                assert!(
                    (got - wanted).abs() < 0.1,
                    "{fs} Hz, {label}: {} Hz asked {wanted:+.1} dB, delivered {got:+.1} dB",
                    hz(FREQS[i])
                );
            }
        }
    }
}

/// Above Nyquist there is no filter to solve with, so those sliders do nothing
/// and must not drag the others off target.
#[test]
fn bands_above_nyquist_drop_out_of_the_solve() {
    let fs = 22_050; // 12k, 14k and 16k are all past 0.49·fs
    let sliders = [12.0f32; BANDS];
    let bands = coeffs(fs, &sliders);
    for centre in FREQS.iter().take(7) {
        let got = analytic_db(&bands, fs, *centre);
        assert!(
            (got - 12.0).abs() < 0.1,
            "{} Hz delivered {got:+.1} dB at {fs} Hz",
            hz(*centre)
        );
    }
    for g in solved(fs, &sliders).iter().skip(7) {
        assert_eq!(*g, 0.0, "a band above Nyquist was given a gain");
    }
}

#[test]
#[ignore = "measurement report, printed rather than asserted"]
fn eq_response() {
    report(44_100);
    report(48_000);
}

/// Does one band's influence on its neighbours scale with its own gain? If the
/// normalized shape `m(b, i) = response at f_i / gain at f_b` is the same at
/// +3 dB as at +12 dB, the interaction is one constant matrix and compensating
/// for it is a single linear solve. If it drifts, the solve has to iterate —
/// which is why `Eq::solve_gains` refines against the exact response.
#[test]
#[ignore = "design measurement, printed rather than asserted"]
fn eq_shape_linearity() {
    for fs in [44_100u32, 48_000] {
        println!("\n=== normalized interaction shape vs gain, fs = {fs} Hz ===");
        println!("m(b, i) for one raw filter at +3, +6, +9, +12 dB\n");
        for (b, own) in FREQS.iter().enumerate() {
            for (i, other) in FREQS.iter().enumerate() {
                if i == b {
                    continue;
                }
                let m: Vec<f32> = [3.0f32, 6.0, 9.0, 12.0]
                    .iter()
                    .map(|g| {
                        Biquad::peaking(fs as f32, *own, Q, *g).response_db(fs as f32, *other) / g
                    })
                    .collect();
                let spread = m.iter().cloned().fold(f32::MIN, f32::max)
                    - m.iter().cloned().fold(f32::MAX, f32::min);
                if m[3] > 0.02 {
                    println!(
                        "  {:>4} -> {:<5} m = {:.3} {:.3} {:.3} {:.3}   spread {spread:.3}",
                        hz(*own),
                        hz(*other),
                        m[0],
                        m[1],
                        m[2],
                        m[3]
                    );
                }
            }
        }
    }
}

/// What the solve costs and where it runs out: the band gains each setting
/// demands, how far the delivered response misses, and how far the swept curve
/// leaves the range the sliders asked for.
#[test]
#[ignore = "measurement report, printed rather than asserted"]
fn eq_solver_limits() {
    for fs in [44_100u32, 48_000] {
        for (label, sliders, _) in settings() {
            let g = solved(fs, &sliders);
            let peak = g.iter().cloned().fold(0.0f32, |a, b| a.max(b.abs()));
            let bands = coeffs(fs, &sliders);
            let err = (0..BANDS)
                .map(|i| (analytic_db(&bands, fs, FREQS[i]) - sliders[i]).abs())
                .fold(0.0f32, f32::max);
            let ((_, hi), (_, lo)) = extremes(&bands, fs, 20.0, fs as f32 * 0.49);
            let asked_hi = sliders.iter().cloned().fold(f32::MIN, f32::max);
            let asked_lo = sliders.iter().cloned().fold(f32::MAX, f32::min);
            if err > 0.02 || hi > asked_hi + 1.0 || lo < asked_lo - 1.0 {
                println!(
                    "{fs} {label:<22} band gain {peak:5.1} dB  miss {err:5.2} dB                       swept {lo:+6.1}..{hi:+6.1} dB (asked {asked_lo:+.0}..{asked_hi:+.0})"
                );
            }
        }
    }
}

/// How long the filters ring. The solve reaches a slider setting by opposing
/// large band gains against each other (12 kHz alone at +12 dB becomes +19.5
/// against −12.0 at 14 kHz), and a high-gain resonance rings longer than a
/// modest one — so the tail is worth a number rather than an assumption. Each
/// row prints the time for the impulse response to fall 60 dB below its peak,
/// solved against the same setting driven straight into the filters.
#[test]
#[ignore = "measurement report, printed rather than asserted"]
fn eq_impulse_decay() {
    /// Milliseconds until |h| stays 60 dB under its own peak.
    fn tail_ms(fs: u32, band_gains: &[f32; BANDS]) -> f32 {
        let filters: Vec<Biquad> = band_gains
            .iter()
            .enumerate()
            .map(|(b, g)| Biquad::peaking(fs as f32, FREQS[b], Q, *g))
            .collect();
        let mut states = [super::State::default(); BANDS];
        let n = fs as usize; // one second is far past any of these
        let mut h = Vec::with_capacity(n);
        for i in 0..n {
            let mut x = if i == 0 { 1.0f32 } else { 0.0 };
            for (f, st) in filters.iter().zip(states.iter_mut()) {
                x = f.process(st, x);
            }
            h.push(x.abs());
        }
        let peak = h.iter().cloned().fold(0.0f32, f32::max);
        let floor = peak * 1e-3;
        let last = h.iter().rposition(|s| *s > floor).unwrap_or(0);
        last as f32 * 1000.0 / fs as f32
    }

    let fs = 48_000u32;
    println!("\n=== impulse tail to -60 dB, fs = {fs} Hz ===");
    println!("{:<24}{:>12}{:>12}", "setting", "raw", "solved");
    for (label, sliders, _) in settings() {
        let raw = tail_ms(fs, &sliders);
        let solved = tail_ms(fs, &solved(fs, &sliders));
        println!("{label:<24}{raw:>9.1} ms{solved:>9.1} ms");
    }
}
