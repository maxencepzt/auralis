//! Stereo image: Mid/Side, phase correlation, balance, width, and a 3-band splitter for
//! per-band analysis.

/// M = (L + R) / 2, S = (L − R) / 2.
pub fn mid_side(left: &[f32], right: &[f32], mid: &mut [f32], side: &mut [f32]) {
    let _ = (left, right, mid, side);
    unimplemented!("contract stub")
}

/// Correlation, balance and width of one band, exponentially smoothed over blocks of any
/// length. Allocation-free.
pub struct StereoMeter {}

impl StereoMeter {
    pub fn new(time_constant_s: f32, sample_rate: f32) -> Self {
        let _ = (time_constant_s, sample_rate);
        unimplemented!("contract stub")
    }

    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        let _ = (left, right);
        unimplemented!("contract stub")
    }

    /// Phase correlation −1..+1 (Σ L·R / √(Σ L² · Σ R²)); 0 for silence.
    pub fn correlation(&self) -> f32 {
        unimplemented!("contract stub")
    }

    /// −1 = all left, 0 = centred, +1 = all right (from the L and R energies); 0 for silence.
    pub fn balance(&self) -> f32 {
        unimplemented!("contract stub")
    }

    /// S_rms / (M_rms + S_rms): 0 = mono, 0.5 = as much side as mid (uncorrelated),
    /// 1 = fully out of phase. 0 for silence.
    pub fn width(&self) -> f32 {
        unimplemented!("contract stub")
    }

    pub fn reset(&mut self) {
        unimplemented!("contract stub")
    }
}

/// Splits a signal into three bands with Linkwitz-Riley 4th-order crossovers
/// (the bands sum back to an all-pass version of the input). One splitter per channel.
pub struct BandSplitter {}

impl BandSplitter {
    pub fn new(sample_rate: f32, low_hz: f32, high_hz: f32) -> Self {
        let _ = (sample_rate, low_hz, high_hz);
        unimplemented!("contract stub")
    }

    /// All slices have the length of `input`. Allocation-free.
    pub fn process(&mut self, input: &[f32], low: &mut [f32], mid: &mut [f32], high: &mut [f32]) {
        let _ = (input, low, mid, high);
        unimplemented!("contract stub")
    }
}
