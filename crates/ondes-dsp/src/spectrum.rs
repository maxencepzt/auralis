//! Magnitude spectrum and its display processing.
//!
//! Pipeline used by the app, per analysis frame:
//! `SpectrumAnalyzer::process` (linear power) → `Averager` → `OctaveSmoother` →
//! `power_to_db` → `apply_slope_db` → `PeakHold` → `LogResampler` (display points).
//! Nothing here allocates after construction.

use crate::window::WindowKind;

/// Lowest dB value produced (stands for silence).
pub const FLOOR_DB: f32 = -180.0;

/// Windowed real FFT (realfft).
pub struct SpectrumAnalyzer {}

impl SpectrumAnalyzer {
    pub fn new(fft_size: usize, window: WindowKind) -> Self {
        let _ = (fft_size, window);
        unimplemented!("contract stub")
    }

    pub fn fft_size(&self) -> usize {
        unimplemented!("contract stub")
    }

    /// `fft_size / 2 + 1`.
    pub fn bins(&self) -> usize {
        unimplemented!("contract stub")
    }

    /// `frame.len() == fft_size` (oldest sample first), `out_power.len() == bins()`.
    /// Linear power scaled so that a sine of peak amplitude A reads `A²` at its peak bin
    /// (window coherent gain compensated): `10·log10(power)` is then the sine's dBFS peak.
    pub fn process(&mut self, frame: &[f32], out_power: &mut [f32]) {
        let _ = (frame, out_power);
        unimplemented!("contract stub")
    }
}

/// Exponential averaging in the power domain.
pub struct Averager {}

impl Averager {
    /// `time_constant_s == 0` means no averaging. `update_interval_s` is the time between pushes.
    pub fn new(bins: usize, time_constant_s: f32, update_interval_s: f32) -> Self {
        let _ = (bins, time_constant_s, update_interval_s);
        unimplemented!("contract stub")
    }

    pub fn push(&mut self, power: &[f32]) {
        let _ = power;
        unimplemented!("contract stub")
    }

    pub fn values(&self) -> &[f32] {
        unimplemented!("contract stub")
    }

    pub fn reset(&mut self) {
        unimplemented!("contract stub")
    }
}

/// Fractional-octave smoothing (power average over a band of 1/`fraction` octave centered on
/// each bin). O(bins) per call.
pub struct OctaveSmoother {}

impl OctaveSmoother {
    /// `fraction`: 3.0 for 1/3 octave, 24.0 for 1/24 octave.
    pub fn new(bins: usize, bin_hz: f32, fraction: f32) -> Self {
        let _ = (bins, bin_hz, fraction);
        unimplemented!("contract stub")
    }

    pub fn apply(&mut self, power: &[f32], out: &mut [f32]) {
        let _ = (power, out);
        unimplemented!("contract stub")
    }
}

/// `10·log10(power)`, floored at [`FLOOR_DB`].
pub fn power_to_db(power: &[f32], out_db: &mut [f32]) {
    let _ = (power, out_db);
    unimplemented!("contract stub")
}

/// Display tilt: adds `db_per_octave · log2(f / 1 kHz)` to each bin (bin 0 untouched).
/// +3 dB/oct makes pink noise flat.
pub fn apply_slope_db(db: &mut [f32], bin_hz: f32, db_per_octave: f32) {
    let _ = (db, bin_hz, db_per_octave);
    unimplemented!("contract stub")
}

/// Per-bin maximum in dB with optional linear release.
pub struct PeakHold {}

impl PeakHold {
    pub fn new(bins: usize) -> Self {
        let _ = bins;
        unimplemented!("contract stub")
    }

    /// `release_db_per_s == 0` holds forever.
    pub fn push(&mut self, db: &[f32], dt_s: f32, release_db_per_s: f32) {
        let _ = (db, dt_s, release_db_per_s);
        unimplemented!("contract stub")
    }

    pub fn values(&self) -> &[f32] {
        unimplemented!("contract stub")
    }

    pub fn reset(&mut self) {
        unimplemented!("contract stub")
    }
}

/// Resamples bins (dB) onto `points` log-spaced frequencies from `f_min` to `f_max`:
/// max over the bins covered by a point when there are several, linear interpolation
/// between bins otherwise.
pub struct LogResampler {}

impl LogResampler {
    pub fn new(points: usize, f_min: f32, f_max: f32, bin_hz: f32, bins: usize) -> Self {
        let _ = (points, f_min, f_max, bin_hz, bins);
        unimplemented!("contract stub")
    }

    pub fn resample(&self, db: &[f32], out: &mut [f32]) {
        let _ = (db, out);
        unimplemented!("contract stub")
    }

    pub fn freq_of_point(&self, i: usize) -> f32 {
        let _ = i;
        unimplemented!("contract stub")
    }
}
