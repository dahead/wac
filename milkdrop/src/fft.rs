//! MilkDrop's own FFT — a verbatim port of fft.cpp (Nullsoft, BSD-licensed).
//!
//! Both of the original's analyzers use this exact transform with the same
//! configuration (`Init(576, 512)`: equalize table on, envelope power 1.0):
//! the shell's `m_fftobj` producing `fSpectrum` (what custom spectrum waves
//! read) and MilkDrop's `myfft` producing `fSpecLeft` (what bass/mid/treb are
//! summed from). Everything is `f32` to match the original's numerics —
//! preset authors tuned against these magnitudes, so the absolute scale
//! matters (custom waves multiply the raw output by `0.15`).

/// Radix-2 FFT with the original's precomputed bit-reversal, twiddle,
/// bell-envelope, and log-equalize tables.
pub struct Fft {
    samples_in: usize,
    /// `NFREQ` — twice the number of output frequency samples.
    nfreq: usize,
    bitrevtable: Vec<usize>,
    /// One `(cos θ, sin θ)` per DFT size (2, 4, …, `nfreq`).
    cossintable: Vec<(f32, f32)>,
    /// Bell-curve input envelope over `samples_in` (empty = disabled).
    envelope: Vec<f32>,
    /// Per-bin output scaling that roughly equalizes bass/treble magnitude
    /// (empty = disabled). Bin 0 scales to zero, killing the DC term.
    equalize: Vec<f32>,
    temp1: Vec<f32>,
    temp2: Vec<f32>,
}

impl std::fmt::Debug for Fft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fft")
            .field("samples_in", &self.samples_in)
            .field("nfreq", &self.nfreq)
            .finish_non_exhaustive()
    }
}

impl Fft {
    /// `samples_in`: waveform samples fed per transform. `samples_out`:
    /// frequency samples produced (must be a power of two).
    pub fn new(samples_in: usize, samples_out: usize, equalize: bool, envelope_power: f32) -> Self {
        let nfreq = samples_out * 2;
        assert!(nfreq.is_power_of_two(), "samples_out must be a power of 2");

        // InitBitRevTable.
        let mut bitrevtable: Vec<usize> = (0..nfreq).collect();
        let mut j = 0usize;
        for i in 0..nfreq {
            if j > i {
                bitrevtable.swap(i, j);
            }
            let mut m = nfreq >> 1;
            while m >= 1 && j >= m {
                j -= m;
                m >>= 1;
            }
            j += m;
        }

        // InitCosSinTable.
        let mut cossintable = Vec::new();
        let mut dftsize = 2usize;
        while dftsize <= nfreq {
            let theta = -2.0 * std::f32::consts::PI / dftsize as f32;
            cossintable.push((theta.cos(), theta.sin()));
            dftsize <<= 1;
        }

        // InitEnvelopeTable: a sine bell over the input window (power 1.0 is
        // one convolution; higher powers fatten the peaks). The original uses
        // truncated 2π/π-halves literals — keep them, they shape the table.
        #[allow(clippy::approx_constant, clippy::excessive_precision)]
        let envelope = if envelope_power > 0.0 {
            let mult = 1.0 / samples_in as f32 * 6.2831853;
            (0..samples_in)
                .map(|i| {
                    let e = 0.5 + 0.5 * (i as f32 * mult - 1.5707963268).sin();
                    if envelope_power == 1.0 {
                        e
                    } else {
                        e.powf(envelope_power)
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        // InitEqualizeTable.
        let equalize = if equalize {
            let scaling = -0.02f32;
            let half = nfreq / 2;
            let inv_half = 1.0 / half as f32;
            (0..half)
                .map(|i| scaling * (((half - i) as f32) * inv_half).ln())
                .collect()
        } else {
            Vec::new()
        };

        Self {
            samples_in,
            nfreq,
            bitrevtable,
            cossintable,
            envelope,
            equalize,
            temp1: vec![0.0; nfreq],
            temp2: vec![0.0; nfreq],
        }
    }

    /// `time_to_frequency_domain`: `input` is `samples_in` time-domain
    /// samples; `out` receives `nfreq/2` magnitudes. The last output bin
    /// represents 1/4 of the input sampling rate.
    pub fn time_to_frequency_domain(&mut self, input: &[f32], out: &mut [f32]) {
        let nfreq = self.nfreq;

        // 1. set up input to the fft (bit-reversed order, envelope applied).
        for i in 0..nfreq {
            let idx = self.bitrevtable[i];
            self.temp1[i] = if idx < self.samples_in {
                if self.envelope.is_empty() {
                    input[idx]
                } else {
                    input[idx] * self.envelope[idx]
                }
            } else {
                0.0
            };
        }
        self.temp2.fill(0.0);

        // 2. perform FFT.
        let real = &mut self.temp1;
        let imag = &mut self.temp2;
        let mut dftsize = 2usize;
        let mut t = 0usize;
        while dftsize <= nfreq {
            let (wpr, wpi) = self.cossintable[t];
            let mut wr = 1.0f32;
            let mut wi = 0.0f32;
            let hdftsize = dftsize >> 1;

            for m in 0..hdftsize {
                let mut i = m;
                while i < nfreq {
                    let j = i + hdftsize;
                    let tempr = wr * real[j] - wi * imag[j];
                    let tempi = wr * imag[j] + wi * real[j];
                    real[j] = real[i] - tempr;
                    imag[j] = imag[i] - tempi;
                    real[i] += tempr;
                    imag[i] += tempi;
                    i += dftsize;
                }
                let wtemp = wr;
                wr = wr * wpr - wi * wpi;
                wi = wi * wpr + wtemp * wpi;
            }

            dftsize <<= 1;
            t += 1;
        }

        // 3. take the magnitude & equalize it (on a log10 scale) for output.
        for (i, o) in out.iter_mut().enumerate().take(nfreq / 2) {
            let mag = (real[i] * real[i] + imag[i] * imag[i]).sqrt();
            *o = if self.equalize.is_empty() {
                mag
            } else {
                self.equalize[i] * mag
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Fft;

    #[test]
    fn sine_peaks_at_its_bin() {
        // A sine with period nfreq/k samples lands in output bin k.
        let mut fft = Fft::new(576, 512, true, 1.0);
        let k = 64.0f32;
        let input: Vec<f32> = (0..576)
            .map(|i| (2.0 * std::f32::consts::PI * k * i as f32 / 1024.0).sin() * 100.0)
            .collect();
        let mut out = vec![0.0f32; 512];
        fft.time_to_frequency_domain(&input, &mut out);
        let peak = out
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        assert!(
            (peak as i32 - 64).abs() <= 1,
            "peak at bin {peak}, expected ~64"
        );
        assert!(out[64] > 10.0 * out[200].max(1e-3), "peak should dominate");
    }

    #[test]
    fn equalize_kills_dc() {
        let mut fft = Fft::new(576, 512, true, 1.0);
        let input = vec![100.0f32; 576]; // pure DC
        let mut out = vec![0.0f32; 512];
        fft.time_to_frequency_domain(&input, &mut out);
        // equalize[0] = -0.02·ln(1) = 0, so the huge DC term is zeroed.
        assert_eq!(out[0], 0.0);
    }
}
