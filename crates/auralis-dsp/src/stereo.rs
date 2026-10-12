//! Stereo image: Mid/Side, phase correlation, balance, width, and a 3-band splitter for
//! per-band analysis.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

/// Mean-square floor (−90 dBFS) below which the meters read 0 instead of flickering on noise.
const SILENCE_MEAN_SQUARE: f32 = 1e-9;

/// M = (L + R) / 2, S = (L − R) / 2.
pub fn mid_side(left: &[f32], right: &[f32], mid: &mut [f32], side: &mut [f32]) {
    for (((&l, &r), m), s) in left.iter().zip(right).zip(mid).zip(side) {
        *m = 0.5 * (l + r);
        *s = 0.5 * (l - r);
    }
}

/// Correlation, balance and width of one band, exponentially smoothed over blocks of any
/// length. Allocation-free.
#[derive(Clone, Debug)]
pub struct StereoMeter {
    time_constant_samples: f32,
    /// Smoothed mean of L², R² and L·R. M² and S² derive from them.
    ll: f32,
    rr: f32,
    lr: f32,
}

impl StereoMeter {
    pub fn new(time_constant_s: f32, sample_rate: f32) -> Self {
        Self {
            time_constant_samples: time_constant_s * sample_rate,
            ll: 0.0,
            rr: 0.0,
            lr: 0.0,
        }
    }

    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let (mut ll, mut rr, mut lr) = (0.0f64, 0.0f64, 0.0f64);
        for (&l, &r) in left.iter().zip(right) {
            let (l, r) = (f64::from(l), f64::from(r));
            ll += l * l;
            rr += r * r;
            lr += l * r;
        }
        // Same block-length-aware smoothing as `level::MeanSquare`.
        let alpha = 1.0 - (-(n as f32) / self.time_constant_samples).exp();
        let n = n as f64;
        self.ll += alpha * ((ll / n) as f32 - self.ll);
        self.rr += alpha * ((rr / n) as f32 - self.rr);
        self.lr += alpha * ((lr / n) as f32 - self.lr);
    }

    /// Phase correlation −1..+1 (Σ L·R / √(Σ L² · Σ R²)); 0 for silence.
    pub fn correlation(&self) -> f32 {
        if self.ll < SILENCE_MEAN_SQUARE || self.rr < SILENCE_MEAN_SQUARE {
            return 0.0;
        }
        (self.lr / (self.ll * self.rr).sqrt()).clamp(-1.0, 1.0)
    }

    /// −1 = all left, 0 = centred, +1 = all right (from the L and R energies); 0 for silence.
    pub fn balance(&self) -> f32 {
        let total = self.ll + self.rr;
        if total < SILENCE_MEAN_SQUARE {
            return 0.0;
        }
        (self.rr - self.ll) / total
    }

    /// S_rms / (M_rms + S_rms): 0 = mono, 0.5 = as much side as mid (uncorrelated),
    /// 1 = fully out of phase. 0 for silence.
    pub fn width(&self) -> f32 {
        let mm = (0.25 * (self.ll + self.rr + 2.0 * self.lr)).max(0.0);
        let ss = (0.25 * (self.ll + self.rr - 2.0 * self.lr)).max(0.0);
        if mm + ss < SILENCE_MEAN_SQUARE {
            return 0.0;
        }
        let (m, s) = (mm.sqrt(), ss.sqrt());
        s / (m + s)
    }

    pub fn reset(&mut self) {
        (self.ll, self.rr, self.lr) = (0.0, 0.0, 0.0);
    }
}

/// RBJ-cookbook biquad, transposed direct form II, f64 state for low-cutoff accuracy.
#[derive(Clone, Copy, Debug)]
struct Biquad {
    b: [f64; 3],
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    /// Q = 1/√2 (Butterworth); `numerator(cos w0, alpha)` gives b0, b1, b2 before scaling.
    fn new(sample_rate: f32, hz: f32, numerator: fn(f64, f64) -> [f64; 3]) -> Self {
        let w0 = TAU * f64::from(hz) / f64::from(sample_rate);
        let (cos, alpha) = (w0.cos(), w0.sin() * FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        Self {
            b: numerator(cos, alpha).map(|b| b / a0),
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn lowpass(sample_rate: f32, hz: f32) -> Self {
        Self::new(sample_rate, hz, |c, _| {
            [(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0]
        })
    }

    fn highpass(sample_rate: f32, hz: f32) -> Self {
        Self::new(sample_rate, hz, |c, _| {
            [(1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0]
        })
    }

    /// 2nd-order all-pass at Q = 1/√2: exactly the LR4 low-pass + high-pass sum.
    fn allpass(sample_rate: f32, hz: f32) -> Self {
        Self::new(sample_rate, hz, |c, a| [1.0 - a, -2.0 * c, 1.0 + a])
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z1;
        self.z1 = self.b[1] * x - self.a1 * y + self.z2;
        self.z2 = self.b[2] * x - self.a2 * y;
        y
    }
}

/// Linkwitz-Riley 4th order: two cascaded Butterworth biquads.
fn lr4(x: f64, stages: &mut [Biquad; 2]) -> f64 {
    let y = stages[0].run(x);
    stages[1].run(y)
}

/// Splits a signal into three bands with Linkwitz-Riley 4th-order crossovers
/// (the bands sum back to an all-pass version of the input). One splitter per channel.
#[derive(Clone, Debug)]
pub struct BandSplitter {
    low_lp: [Biquad; 2],
    low_hp: [Biquad; 2],
    high_lp: [Biquad; 2],
    high_hp: [Biquad; 2],
    /// Gives the low band the same phase as mid + high (the high crossover's all-pass).
    low_compensation: Biquad,
}

impl BandSplitter {
    pub fn new(sample_rate: f32, low_hz: f32, high_hz: f32) -> Self {
        let lp = |hz| [Biquad::lowpass(sample_rate, hz); 2];
        let hp = |hz| [Biquad::highpass(sample_rate, hz); 2];
        Self {
            low_lp: lp(low_hz),
            low_hp: hp(low_hz),
            high_lp: lp(high_hz),
            high_hp: hp(high_hz),
            low_compensation: Biquad::allpass(sample_rate, high_hz),
        }
    }

    /// All slices have the length of `input`. Allocation-free.
    pub fn process(&mut self, input: &[f32], low: &mut [f32], mid: &mut [f32], high: &mut [f32]) {
        for (((&x, l), m), h) in input.iter().zip(low).zip(mid).zip(high) {
            let x = f64::from(x);
            let above_low = lr4(x, &mut self.low_hp);
            *l = self.low_compensation.run(lr4(x, &mut self.low_lp)) as f32;
            *m = lr4(above_low, &mut self.high_lp) as f32;
            *h = lr4(above_low, &mut self.high_hp) as f32;
        }
    }
}
