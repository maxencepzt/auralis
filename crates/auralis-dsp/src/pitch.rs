//! Fundamental frequency detection (YIN), shared by the spectrum label, the oscilloscope
//! trigger and the tuner.

use crate::level::{rms, to_db};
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
pub struct PitchDetector {}

impl PitchDetector {
    /// `window` samples per detection; must cover at least two periods of `min_hz`.
    pub fn new(
        algorithm: Algorithm,
        sample_rate: f32,
        window: usize,
        min_hz: f32,
        max_hz: f32,
    ) -> Self {
        let _ = (algorithm, sample_rate, window, min_hz, max_hz);
        unimplemented!("contract stub")
    }

    pub fn window(&self) -> usize {
        unimplemented!("contract stub")
    }

    /// `frame.len() == window()`. `None` for silence, noise or out-of-range pitch.
    pub fn detect(&mut self, frame: &[f32]) -> Option<Pitch> {
        let _ = frame;
        unimplemented!("contract stub")
    }
}

/// Levels in dB of harmonics 1..=`out.len()` of `f0`: maximum of `power` (linear power
/// spectrum, as from `SpectrumAnalyzer`) within ±3 % of k·f0. `FLOOR_DB` above Nyquist.
pub fn harmonic_levels(power: &[f32], bin_hz: f32, f0: f32, out: &mut [f32]) {
    let _ = (power, bin_hz, f0, out);
    unimplemented!("contract stub")
}
