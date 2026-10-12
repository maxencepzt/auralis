//! Magnitude spectrum and its display processing.
//!
//! Pipeline used by the app, per analysis frame:
//! `SpectrumAnalyzer::process` (linear power) → `Averager` → `OctaveSmoother` →
//! `power_to_db` → `apply_slope_db` → `PeakHold` → `LogResampler` (display points).
//! Nothing here allocates after construction.

use crate::window::{WindowKind, coefficients};
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Lowest dB value produced (stands for silence).
pub const FLOOR_DB: f32 = -180.0;

/// Windowed real FFT (realfft).
pub struct SpectrumAnalyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    scratch: Vec<Complex<f32>>,
    output: Vec<Complex<f32>>,
    scale: f32,
}

impl SpectrumAnalyzer {
    pub fn new(fft_size: usize, window: WindowKind) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(fft_size);
        let window = coefficients(window, fft_size);
        // A sine of amplitude A gives |X| = A · Σw / 2 at its peak bin.
        let half_sum: f32 = window.iter().sum::<f32>() / 2.0;
        Self {
            input: fft.make_input_vec(),
            scratch: fft.make_scratch_vec(),
            output: fft.make_output_vec(),
            fft,
            window,
            scale: 1.0 / (half_sum * half_sum),
        }
    }

    pub fn fft_size(&self) -> usize {
        self.window.len()
    }

    /// `fft_size / 2 + 1`.
    pub fn bins(&self) -> usize {
        self.output.len()
    }

    /// `frame.len() == fft_size` (oldest sample first), `out_power.len() == bins()`.
    /// Linear power scaled so that a sine of peak amplitude A reads `A²` at its peak bin
    /// (window coherent gain compensated): `10·log10(power)` is then the sine's dBFS peak.
    pub fn process(&mut self, frame: &[f32], out_power: &mut [f32]) {
        for ((x, s), w) in self.input.iter_mut().zip(frame).zip(&self.window) {
            *x = s * w;
        }
        self.fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
            .expect("buffers sized by the planner");
        for (p, c) in out_power.iter_mut().zip(&self.output) {
            *p = c.norm_sqr() * self.scale;
        }
        // DC and Nyquist have no mirror image: a constant A reads A², not 4·A².
        let last = out_power.len() - 1;
        out_power[0] *= 0.25;
        out_power[last] *= 0.25;
    }
}

/// Exponential averaging in the power domain, asymmetric so peaks show up at once.
pub struct Averager {
    attack_s: f32,
    release_s: f32,
    values: Vec<f32>,
    primed: bool,
}

impl Averager {
    /// Rises with time constant `attack_s` and falls with `release_s`; 0 means instant.
    pub fn new(bins: usize, attack_s: f32, release_s: f32) -> Self {
        Self {
            attack_s,
            release_s,
            values: vec![0.0; bins],
            primed: false,
        }
    }

    /// `dt_s` is the real time elapsed since the previous push.
    pub fn push(&mut self, power: &[f32], dt_s: f32) {
        if !self.primed {
            self.values.copy_from_slice(power);
            self.primed = true;
            return;
        }
        let alpha = |tc: f32| {
            if tc > 0.0 {
                1.0 - (-dt_s / tc).exp()
            } else {
                1.0
            }
        };
        let (up, down) = (alpha(self.attack_s), alpha(self.release_s));
        for (v, p) in self.values.iter_mut().zip(power) {
            let a = if *p > *v { up } else { down };
            *v += a * (p - *v);
        }
    }

    pub fn values(&self) -> &[f32] {
        &self.values
    }

    pub fn reset(&mut self) {
        self.values.fill(0.0);
        self.primed = false;
    }
}

/// Fractional-octave smoothing (power average over a band of 1/`fraction` octave centered on
/// each bin). O(bins) per call.
pub struct OctaveSmoother {
    /// Inclusive bin range averaged for each output bin.
    bands: Vec<(usize, usize)>,
    /// f64 so that subtracting two large running sums keeps quiet bands accurate.
    prefix: Vec<f64>,
}

impl OctaveSmoother {
    /// `fraction`: 3.0 for 1/3 octave, 24.0 for 1/24 octave.
    pub fn new(bins: usize, bin_hz: f32, fraction: f32) -> Self {
        // Band edges in bins are ratios of the bin index, so the bin width cancels out.
        let _ = bin_hz;
        let half = 2f64.powf(1.0 / (2.0 * f64::from(fraction)));
        let bands = (0..bins)
            .map(|k| {
                // Rounded edges keep narrow bands symmetric around the bin.
                let lo = (k as f64 / half).round() as usize;
                let hi = ((k as f64 * half).round() as usize).min(bins - 1);
                (lo.min(k), hi.max(k))
            })
            .collect();
        Self {
            bands,
            prefix: vec![0.0; bins + 1],
        }
    }

    pub fn apply(&mut self, power: &[f32], out: &mut [f32]) {
        for (i, &p) in power.iter().enumerate() {
            self.prefix[i + 1] = self.prefix[i] + f64::from(p);
        }
        for (o, &(lo, hi)) in out.iter_mut().zip(&self.bands) {
            let sum = self.prefix[hi + 1] - self.prefix[lo];
            *o = (sum / (hi + 1 - lo) as f64).max(0.0) as f32;
        }
    }
}

/// `10·log10(power)`, floored at [`FLOOR_DB`].
pub fn power_to_db(power: &[f32], out_db: &mut [f32]) {
    for (d, p) in out_db.iter_mut().zip(power) {
        // log10(0) = −inf and NaN both resolve to the floor through `max`.
        *d = (10.0 * p.log10()).max(FLOOR_DB);
    }
}

/// Display tilt: adds `db_per_octave · log2(f / 1 kHz)` to each bin (bin 0 untouched).
/// +3 dB/oct makes pink noise flat.
pub fn apply_slope_db(db: &mut [f32], bin_hz: f32, db_per_octave: f32) {
    for (k, d) in db.iter_mut().enumerate().skip(1) {
        *d += db_per_octave * (k as f32 * bin_hz / 1000.0).log2();
    }
}

/// Per-bin maximum in dB with optional linear release.
pub struct PeakHold {
    values: Vec<f32>,
}

impl PeakHold {
    pub fn new(bins: usize) -> Self {
        Self {
            values: vec![FLOOR_DB; bins],
        }
    }

    /// `release_db_per_s == 0` holds forever.
    pub fn push(&mut self, db: &[f32], dt_s: f32, release_db_per_s: f32) {
        let fall = release_db_per_s * dt_s;
        for (v, &d) in self.values.iter_mut().zip(db) {
            *v = d.max(*v - fall);
        }
    }

    pub fn values(&self) -> &[f32] {
        &self.values
    }

    pub fn reset(&mut self) {
        self.values.fill(FLOOR_DB);
    }
}

#[derive(Clone, Copy, Debug)]
enum Pick {
    /// Max over bins `start..=end`.
    Max(usize, usize),
    /// `db[bin] + frac · (db[bin + 1] − db[bin])`.
    Lerp(usize, f32),
}

/// Resamples bins (dB) onto `points` log-spaced frequencies from `f_min` to `f_max`:
/// max over the bins covered by a point when there are several, linear interpolation
/// between bins otherwise.
pub struct LogResampler {
    freqs: Vec<f32>,
    picks: Vec<Pick>,
}

impl LogResampler {
    pub fn new(points: usize, f_min: f32, f_max: f32, bin_hz: f32, bins: usize) -> Self {
        let (f_min, bin_hz) = (f64::from(f_min), f64::from(bin_hz));
        let step = if points > 1 {
            (f64::from(f_max) / f_min).powf(1.0 / (points - 1) as f64)
        } else {
            1.0
        };
        let last = bins - 1;
        let freqs: Vec<f64> = (0..points).map(|i| f_min * step.powi(i as i32)).collect();
        let picks = freqs
            .iter()
            .map(|&f| {
                // Band edges (in bins) are the geometric midpoints to the neighbouring points.
                let (lo, hi) = (f / step.sqrt() / bin_hz, f * step.sqrt() / bin_hz);
                // Bands tile the axis, so taking bins with centers in [lo, hi) loses no peak.
                let start = lo.ceil() as usize;
                let end = ((hi.ceil() as usize).saturating_sub(1)).min(last);
                if hi - lo >= 1.0 && start <= end {
                    Pick::Max(start, end)
                } else {
                    let pos = (f / bin_hz).min(last as f64);
                    let bin = (pos as usize).min(last.saturating_sub(1));
                    Pick::Lerp(bin, (pos - bin as f64) as f32)
                }
            })
            .collect();
        Self {
            freqs: freqs.iter().map(|&f| f as f32).collect(),
            picks,
        }
    }

    pub fn resample(&self, db: &[f32], out: &mut [f32]) {
        for (o, pick) in out.iter_mut().zip(&self.picks) {
            *o = match *pick {
                Pick::Max(start, end) => db[start..=end].iter().fold(FLOOR_DB, |m, &d| m.max(d)),
                Pick::Lerp(bin, frac) => {
                    let next = db.get(bin + 1).copied().unwrap_or(db[bin]);
                    db[bin] + frac * (next - db[bin])
                }
            };
        }
    }

    pub fn freq_of_point(&self, i: usize) -> f32 {
        self.freqs[i]
    }
}
