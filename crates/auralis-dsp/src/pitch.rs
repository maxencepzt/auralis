//! Fundamental frequency detection (YIN), shared by the spectrum label, the oscilloscope
//! trigger and the tuner.

use crate::level::{rms, to_db};
use crate::spectrum::FLOOR_DB;
use crate::window::{WindowKind, coefficients};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pitch {
    pub freq_hz: f32,
    /// 0..1, 1 = perfectly periodic (1 − YIN's normalized difference at the chosen lag).
    pub clarity: f32,
}

const THRESHOLD: f32 = 0.15;
const SILENCE_DB: f32 = -70.0;

/// YIN with an FFT-based difference function (O(n log n)), allocation-free after `new`.
pub struct Yin {
    sample_rate: f32,
    min_hz: f32,
    max_hz: f32,
    window: usize,
    /// Integration window (window / 2).
    half: usize,
    tau_min: usize,
    tau_max: usize,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    head: Vec<f32>,
    frame: Vec<f32>,
    head_spec: Vec<Complex<f32>>,
    frame_spec: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    diff: Vec<f32>,
    cmnd: Vec<f32>,
}

impl Yin {
    /// `window` samples per detection; must cover at least two periods of `min_hz`.
    pub fn new(sample_rate: f32, window: usize, min_hz: f32, max_hz: f32) -> Self {
        let half = window / 2;
        let tau_min = ((sample_rate / max_hz).floor() as usize).max(2);
        let tau_max = ((sample_rate / min_hz).ceil() as usize).min(half);
        let mut planner = RealFftPlanner::new();
        let forward = planner.plan_fft_forward(window);
        let inverse = planner.plan_fft_inverse(window);
        let scratch_len = forward.get_scratch_len().max(inverse.get_scratch_len());
        Self {
            sample_rate,
            min_hz,
            max_hz,
            window,
            half,
            tau_min,
            tau_max,
            head: forward.make_input_vec(),
            frame: forward.make_input_vec(),
            head_spec: forward.make_output_vec(),
            frame_spec: forward.make_output_vec(),
            scratch: vec![Complex::default(); scratch_len],
            diff: vec![0.0; tau_max + 1],
            cmnd: vec![1.0; tau_max + 1],
            forward,
            inverse,
        }
    }

    pub fn window(&self) -> usize {
        self.window
    }

    /// `frame.len() == window()`. `None` for silence, noise or out-of-range pitch.
    pub fn detect(&mut self, frame: &[f32]) -> Option<Pitch> {
        assert_eq!(frame.len(), self.window);
        if to_db(rms(frame)) < SILENCE_DB || self.tau_min >= self.tau_max {
            return None;
        }
        self.difference(frame);
        self.normalize();

        let mut tau = (self.tau_min..=self.tau_max).find(|&t| self.cmnd[t] < THRESHOLD)?;
        while tau < self.tau_max && self.cmnd[tau + 1] < self.cmnd[tau] {
            tau += 1;
        }
        let freq_hz = self.sample_rate / (tau as f32 + self.parabolic_shift(tau));
        if !(self.min_hz..=self.max_hz).contains(&freq_hz) {
            return None;
        }
        Some(Pitch {
            freq_hz,
            clarity: (1.0 - self.cmnd[tau]).clamp(0.0, 1.0),
        })
    }

    /// d(τ) = Σ_{j<W} (x_j − x_{j+τ})² = e(0) + e(τ) − 2·r(τ), with r from one FFT correlation.
    fn difference(&mut self, frame: &[f32]) {
        let n = self.window;
        // Only x[..W] is correlated against the whole frame; j + τ < n so nothing wraps.
        self.head[..self.half].copy_from_slice(&frame[..self.half]);
        self.head[self.half..].fill(0.0);
        self.frame.copy_from_slice(frame);
        let sized = "FFT buffers sized in new";
        self.forward
            .process_with_scratch(&mut self.head, &mut self.head_spec, &mut self.scratch)
            .expect(sized);
        self.forward
            .process_with_scratch(&mut self.frame, &mut self.frame_spec, &mut self.scratch)
            .expect(sized);
        for (h, f) in self.head_spec.iter_mut().zip(&self.frame_spec) {
            *h = h.conj() * f;
        }
        // Real at DC and Nyquist in theory; force it so realfft accepts the spectrum.
        self.head_spec[0].im = 0.0;
        if n.is_multiple_of(2) {
            self.head_spec[n / 2].im = 0.0;
        }
        self.inverse
            .process_with_scratch(&mut self.head_spec, &mut self.head, &mut self.scratch)
            .expect(sized);
        let corr = &self.head;

        let sq = |i: usize| f64::from(frame[i]) * f64::from(frame[i]);
        let e0: f64 = (0..self.half).map(sq).sum();
        let mut e_tau = e0;
        self.diff[0] = 0.0;
        for (tau, d) in self.diff.iter_mut().enumerate().skip(1) {
            e_tau += sq(tau + self.half - 1) - sq(tau - 1);
            let value = e0 + e_tau - 2.0 * f64::from(corr[tau]) / n as f64;
            *d = value.max(0.0) as f32;
        }
    }

    /// Cumulative mean normalized difference d'(τ) = d(τ)·τ / Σ_{k≤τ} d(k).
    fn normalize(&mut self) {
        let mut sum = 0.0;
        self.cmnd[0] = 1.0;
        for tau in 1..=self.tau_max {
            sum += self.diff[tau];
            self.cmnd[tau] = if sum > 0.0 {
                self.diff[tau] * tau as f32 / sum
            } else {
                1.0
            };
        }
    }

    /// Sub-sample offset of the minimum of d around `tau`.
    fn parabolic_shift(&self, tau: usize) -> f32 {
        if tau < 2 || tau >= self.tau_max {
            return 0.0;
        }
        let (a, b, c) = (self.diff[tau - 1], self.diff[tau], self.diff[tau + 1]);
        let curvature = a - 2.0 * b + c;
        if curvature > 0.0 {
            (0.5 * (a - c) / curvature).clamp(-1.0, 1.0)
        } else {
            0.0
        }
    }
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Algorithm {
    #[default]
    Yin,
    /// Normalized autocorrelation peak.
    Autocorrelation,
    /// Strongest spectral peak, refined by interpolation.
    FftPeak,
}

/// The three algorithms behind one interface; allocation-free `detect` after `new`.
pub struct PitchDetector {
    engine: Engine,
}

enum Engine {
    Yin(Yin),
    Autocorrelation(Autocorrelation),
    FftPeak(FftPeak),
}

impl PitchDetector {
    /// `window` samples per detection; must cover at least two periods of `min_hz`.
    pub fn new(
        algorithm: Algorithm,
        sample_rate: f32,
        window: usize,
        min_hz: f32,
        max_hz: f32,
    ) -> Self {
        let yin = || Yin::new(sample_rate, window, min_hz, max_hz);
        let engine = match algorithm {
            Algorithm::Yin => Engine::Yin(yin()),
            Algorithm::Autocorrelation => {
                let yin = yin();
                Engine::Autocorrelation(Autocorrelation {
                    nsdf: vec![0.0; yin.tau_max + 1],
                    yin,
                })
            }
            Algorithm::FftPeak => {
                Engine::FftPeak(FftPeak::new(sample_rate, window, min_hz, max_hz))
            }
        };
        Self { engine }
    }

    pub fn window(&self) -> usize {
        match &self.engine {
            Engine::Yin(yin) => yin.window(),
            Engine::Autocorrelation(acf) => acf.yin.window(),
            Engine::FftPeak(fft) => fft.window.len(),
        }
    }

    /// `frame.len() == window()`. `None` for silence, noise or out-of-range pitch.
    pub fn detect(&mut self, frame: &[f32]) -> Option<Pitch> {
        match &mut self.engine {
            Engine::Yin(yin) => yin.detect(frame),
            Engine::Autocorrelation(acf) => acf.detect(frame),
            Engine::FftPeak(fft) => fft.detect(frame),
        }
    }
}

/// McLeod's normalized square difference n(τ) = 1 − d(τ) / (e(0) + e(τ)) = 2·r(τ) / (e(0) +
/// e(τ)), in −1..1, built on YIN's difference function and buffers.
struct Autocorrelation {
    yin: Yin,
    nsdf: Vec<f32>,
}

impl Autocorrelation {
    fn detect(&mut self, frame: &[f32]) -> Option<Pitch> {
        let yin = &mut self.yin;
        assert_eq!(frame.len(), yin.window);
        if to_db(rms(frame)) < SILENCE_DB || yin.tau_min >= yin.tau_max {
            return None;
        }
        yin.difference(frame);
        let sq = |i: usize| f64::from(frame[i]) * f64::from(frame[i]);
        let e0: f64 = (0..yin.half).map(sq).sum();
        let mut e_tau = e0;
        self.nsdf[0] = 1.0;
        for tau in 1..=yin.tau_max {
            e_tau += sq(tau + yin.half - 1) - sq(tau - 1);
            let energy = e0 + e_tau;
            self.nsdf[tau] = if energy > 0.0 {
                (1.0 - f64::from(yin.diff[tau]) / energy) as f32
            } else {
                0.0
            };
        }

        let nsdf = &self.nsdf;
        // Lags before the first dip below zero still sit on the zero-lag peak.
        let dip = (1..=yin.tau_max).find(|&t| nsdf[t] < 0.0)?;
        let mut tau = (dip.max(yin.tau_min)..=yin.tau_max).find(|&t| nsdf[t] > 1.0 - THRESHOLD)?;
        while tau < yin.tau_max && nsdf[tau + 1] > nsdf[tau] {
            tau += 1;
        }
        let shift = if tau < yin.tau_max {
            peak_shift(nsdf[tau - 1], nsdf[tau], nsdf[tau + 1])
        } else {
            0.0
        };
        let freq_hz = yin.sample_rate / (tau as f32 + shift);
        if !(yin.min_hz..=yin.max_hz).contains(&freq_hz) {
            return None;
        }
        Some(Pitch {
            freq_hz,
            clarity: nsdf[tau].clamp(0.0, 1.0),
        })
    }
}

/// Main-lobe half-width of the Blackman-Harris window, in bins.
const LOBE_BINS: f32 = 4.0;
/// Highest sub-harmonic of the strongest peak checked for a weaker fundamental.
const MAX_DIVISOR: usize = 4;
/// A sub-harmonic peak counts as the fundamental down to −30 dB below the strongest peak.
const SUBHARMONIC_RATIO: f32 = 1e-3;

/// Strongest spectral peak, moved down to its lowest present sub-harmonic, refined by
/// quadratic interpolation on log power (near exact for the Gaussian-like Blackman-Harris).
struct FftPeak {
    sample_rate: f32,
    min_hz: f32,
    max_hz: f32,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    power: Vec<f32>,
}

impl FftPeak {
    fn new(sample_rate: f32, window: usize, min_hz: f32, max_hz: f32) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(window);
        let spectrum = fft.make_output_vec();
        Self {
            sample_rate,
            min_hz,
            max_hz,
            window: coefficients(WindowKind::BlackmanHarris, window),
            input: fft.make_input_vec(),
            scratch: fft.make_scratch_vec(),
            power: vec![0.0; spectrum.len()],
            spectrum,
            fft,
        }
    }

    fn detect(&mut self, frame: &[f32]) -> Option<Pitch> {
        assert_eq!(frame.len(), self.window.len());
        if to_db(rms(frame)) < SILENCE_DB {
            return None;
        }
        for ((x, s), w) in self.input.iter_mut().zip(frame).zip(&self.window) {
            *x = s * w;
        }
        self.fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch)
            .expect("FFT buffers sized in new");
        for (p, c) in self.power.iter_mut().zip(&self.spectrum) {
            *p = c.norm_sqr();
        }

        let p = &self.power;
        let bin_hz = self.sample_rate / self.window.len() as f32;
        let lo = (self.min_hz / bin_hz).floor() as usize;
        let hi = (self.max_hz / bin_hz).ceil() as usize;
        let strongest = strongest_peak(p, lo, hi)?;
        // A weak fundamental under a stronger harmonic: take the lowest present sub-harmonic.
        let bin = (2..=MAX_DIVISOR)
            .rev()
            .find_map(|d| {
                let target = strongest as f32 / d as f32;
                let from = (target * 0.97).floor() as usize;
                let to = (target * 1.03).ceil() as usize;
                strongest_peak(p, from.max(lo), to.min(hi))
                    .filter(|&b| p[b] >= p[strongest] * SUBHARMONIC_RATIO)
            })
            .unwrap_or(strongest);

        let ln = |b: usize| p[b].max(f32::MIN_POSITIVE).ln();
        let freq_hz = (bin as f32 + peak_shift(ln(bin - 1), ln(bin), ln(bin + 1))) * bin_hz;
        if !(self.min_hz..=self.max_hz).contains(&freq_hz) {
            return None;
        }
        Some(Pitch {
            freq_hz,
            clarity: harmonic_fraction(p, freq_hz / bin_hz),
        })
    }
}

/// Index of the strongest local maximum of `p` within `lo..=hi`.
fn strongest_peak(p: &[f32], lo: usize, hi: usize) -> Option<usize> {
    (lo.max(1)..=hi.min(p.len().saturating_sub(2)))
        .filter(|&b| p[b] > p[b - 1] && p[b] >= p[b + 1])
        .max_by(|&a, &b| p[a].total_cmp(&p[b]))
}

/// Share of the power (DC excluded) within the main lobes of the harmonics of `f0_bins`.
fn harmonic_fraction(p: &[f32], f0_bins: f32) -> f32 {
    let (mut harmonic, mut total) = (0.0, 0.0);
    for (b, &power) in p.iter().enumerate().skip(1) {
        let k = (b as f32 / f0_bins).round();
        if k >= 1.0 && (b as f32 - k * f0_bins).abs() <= LOBE_BINS {
            harmonic += f64::from(power);
        }
        total += f64::from(power);
    }
    if total > 0.0 {
        (harmonic / total) as f32
    } else {
        0.0
    }
}

/// Sub-sample offset of the vertex of the parabola through (−1, a), (0, b), (1, c), for a
/// maximum at b.
fn peak_shift(a: f32, b: f32, c: f32) -> f32 {
    let curvature = a - 2.0 * b + c;
    if curvature < 0.0 {
        (0.5 * (a - c) / curvature).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// Levels in dB of harmonics 1..=`out.len()` of `f0`: maximum of `power` (linear power
/// spectrum, as from `SpectrumAnalyzer`) within ±3 % of k·f0. `FLOOR_DB` above Nyquist.
pub fn harmonic_levels(power: &[f32], bin_hz: f32, f0: f32, out: &mut [f32]) {
    let last = power.len().saturating_sub(1);
    for (k, level) in out.iter_mut().enumerate() {
        let f = f0 * (k + 1) as f32;
        *level = if f > 0.0 && f <= last as f32 * bin_hz {
            let from = (f * 0.97 / bin_hz).floor() as usize;
            let to = ((f * 1.03 / bin_hz).ceil() as usize).min(last);
            let max = power[from..=to].iter().fold(0.0f32, |m, &p| m.max(p));
            (10.0 * max.log10()).max(FLOOR_DB)
        } else {
            FLOOR_DB
        };
    }
}
