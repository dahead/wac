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

use super::{BANDS, Biquad, Eq, FREQS, Q};

/// Seconds of settling discarded before measuring, and seconds measured. The
/// slowest band (60 Hz at Q 1.41) decays in roughly 7.5 ms, so half a second
/// is some sixty time constants even with ten filters in series.
const WINDOW_SECS: f32 = 0.5;

/// The coefficient set `Eq` builds for these gains — what the analytic
/// instrument reads, so it cannot drift from what `process` actually runs.
fn coeffs(fs: u32, gains: &[f32; BANDS]) -> [Biquad; BANDS] {
    let mut eq = Eq::new(fs, 1);
    eq.set_gains(gains);
    eq.bands
}

/// Steady-state gain at `f` in dB, measured by pushing a tone through
/// `Eq::process` and correlating input and output against the probe frequency.
/// The ratio of the two magnitudes cancels any window-edge leakage.
fn probe_db(fs: u32, gains: &[f32; BANDS], f: f32) -> f32 {
    let mut eq = Eq::new(fs, 1);
    eq.set_enabled(true);
    eq.set_gains(gains);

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
    let w = 2.0 * std::f64::consts::PI * f as f64 / fs as f64;
    let (s1, c1) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    let mut mag = 1.0f64;
    for b in bands {
        let (b0, b1a1, b2, a2) = (b.b0 as f64, b.b1a1 as f64, b.b2 as f64, b.a2 as f64);
        let num = ((b0 + b1a1 * c1 + b2 * c2).powi(2) + (b1a1 * s1 + b2 * s2).powi(2)).sqrt();
        let den = ((1.0 + b1a1 * c1 + a2 * c2).powi(2) + (b1a1 * s1 + a2 * s2).powi(2)).sqrt();
        mag *= num / den;
    }
    (20.0 * mag.log10()) as f32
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

/// Print both instruments at every band centre for one gain setting, plus the
/// swept peak, and return the worst probe-vs-analytic disagreement.
fn line(label: &str, fs: u32, gains: &[f32; BANDS]) -> f32 {
    let bands = coeffs(fs, gains);
    let mut worst = 0.0f32;
    print!("{label:<22}");
    for f in FREQS {
        let (p, a) = (probe_db(fs, gains, f), analytic_db(&bands, fs, f));
        worst = worst.max((p - a).abs());
        print!("{p:>7.1}");
    }
    let ((pf, pd), _) = extremes(&bands, fs, 20.0, fs as f32 * 0.49);
    println!("   peak {pd:+.1} dB at {} Hz", pf as u32);
    worst
}

fn report(fs: u32) {
    let bw_oct = 2.0 / std::f32::consts::LN_2 * (1.0 / (2.0 * Q)).asinh();
    println!("\n=== EQ magnitude response, fs = {fs} Hz ===");
    println!("Q = {Q} for all ten bands = {bw_oct:.2} octave bandwidth (-3 dB).\n");

    println!("Neighbour spacing in octaves — how far apart the fixed centres sit:");
    for i in 0..BANDS - 1 {
        let oct = (FREQS[i + 1] / FREQS[i]).log2();
        let flag = if oct < bw_oct / 2.0 {
            "  <-- closer than half a bandwidth"
        } else {
            ""
        };
        println!(
            "  {:>5} -> {:<5} {oct:.2}{flag}",
            hz(FREQS[i]),
            hz(FREQS[i + 1])
        );
    }

    println!("\n[1] one band at +12 dB, measured at every band centre (dB)");
    print!("{:<22}", "band \\ measured at");
    for f in FREQS {
        print!("{:>7}", hz(f));
    }
    println!();
    let mut worst = 0.0f32;
    for b in 0..BANDS {
        let mut gains = [0.0f32; BANDS];
        gains[b] = 12.0;
        worst = worst.max(line(&format!("  {} alone", hz(FREQS[b])), fs, &gains));
    }

    println!("\n[2] groups at +12 dB, measured at every band centre (dB)");
    print!("{:<22}", "sliders up");
    for f in FREQS {
        print!("{:>7}", hz(f));
    }
    println!();

    worst = worst.max(line("  all ten", fs, &[12.0; BANDS]));

    let mut top3 = [0.0f32; BANDS];
    top3[7] = 12.0;
    top3[8] = 12.0;
    top3[9] = 12.0;
    worst = worst.max(line("  12k+14k+16k", fs, &top3));

    let mut bottom2 = [0.0f32; BANDS];
    bottom2[0] = 12.0;
    bottom2[1] = 12.0;
    worst = worst.max(line("  60+170", fs, &bottom2));
    let (_, dip) = extremes(&coeffs(fs, &bottom2), fs, FREQS[0], FREQS[1]);
    println!(
        "{:<22} dip between 60 and 170 Hz: {:+.1} dB at {} Hz",
        "", dip.1, dip.0 as u32
    );

    let mut cut3 = [0.0f32; BANDS];
    cut3[7] = -12.0;
    cut3[8] = -12.0;
    cut3[9] = -12.0;
    worst = worst.max(line("  12k+14k+16k cut", fs, &cut3));

    println!("\nprobe vs analytic: worst disagreement {worst:.3} dB over this report");
}

#[test]
fn the_probe_reads_a_planted_boost() {
    let mut gains = [0.0f32; BANDS];
    gains[4] = 12.0; // 1 kHz
    let centre = probe_db(48_000, &gains, FREQS[4]);
    assert!(
        (centre - 12.0).abs() < 0.2,
        "a planted +12 dB at 1 kHz read as {centre:+.2} dB"
    );
    let far = probe_db(48_000, &gains, 60.0);
    assert!(
        far.abs() < 0.5,
        "a band at 1 kHz moved 60 Hz by {far:+.2} dB"
    );
    let flat = probe_db(48_000, &[0.0; BANDS], 1000.0);
    assert!(flat.abs() < 0.05, "a flat EQ read {flat:+.2} dB");
}

#[test]
fn probe_matches_the_analytic_response() {
    let gains = [12.0f32; BANDS]; // worst case: all ten interacting
    let bands = coeffs(48_000, &gains);
    let mut worst = 0.0f32;
    for f in [
        40.0, 60.0, 170.0, 310.0, 600.0, 1000.0, 3000.0, 6000.0, 12000.0, 14000.0, 16000.0, 19000.0,
    ] {
        let d = (probe_db(48_000, &gains, f) - analytic_db(&bands, 48_000, f)).abs();
        worst = worst.max(d);
    }
    assert!(worst < 0.1, "probe and analytic disagree by {worst:.3} dB");
}

#[test]
#[ignore = "measurement report, printed rather than asserted"]
fn eq_response() {
    report(44_100);
    report(48_000);
}
