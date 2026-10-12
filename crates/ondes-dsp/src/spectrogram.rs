//! Spectrogram column mapping: FFT bins (dB) → fixed number of rows on a frequency scale.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FreqScale {
    #[default]
    Log,
    Mel,
    Linear,
}

/// Row 0 is `f_min` (bottom), row `rows - 1` is `f_max`. A row covering several bins takes
/// their maximum; a row narrower than a bin interpolates linearly. Allocation-free `map`.
pub struct ColumnMapper {}

impl ColumnMapper {
    pub fn new(
        scale: FreqScale,
        rows: usize,
        f_min: f32,
        f_max: f32,
        bin_hz: f32,
        bins: usize,
    ) -> Self {
        let _ = (scale, rows, f_min, f_max, bin_hz, bins);
        unimplemented!("contract stub")
    }

    pub fn rows(&self) -> usize {
        unimplemented!("contract stub")
    }

    /// `db.len() == bins`, `out.len() == rows`.
    pub fn map(&self, db: &[f32], out: &mut [f32]) {
        let _ = (db, out);
        unimplemented!("contract stub")
    }

    /// Fractional row (0..rows) where `freq_hz` sits, for axis labels.
    pub fn row_of_freq(&self, freq_hz: f32) -> f32 {
        let _ = freq_hz;
        unimplemented!("contract stub")
    }

    /// Center frequency of a fractional row.
    pub fn freq_of_row(&self, row: f32) -> f32 {
        let _ = row;
        unimplemented!("contract stub")
    }
}
