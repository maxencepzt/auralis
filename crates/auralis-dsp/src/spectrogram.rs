//! Spectrogram column mapping: FFT bins (dB) → fixed number of rows on a frequency scale.

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FreqScale {
    #[default]
    Log,
    Mel,
    Linear,
}

impl FreqScale {
    fn to_scale(self, hz: f32) -> f32 {
        match self {
            Self::Log => hz.log2(),
            Self::Mel => 2595.0 * (1.0 + hz / 700.0).log10(),
            Self::Linear => hz,
        }
    }

    fn to_hz(self, s: f32) -> f32 {
        match self {
            Self::Log => s.exp2(),
            Self::Mel => 700.0 * (10f32.powf(s / 2595.0) - 1.0),
            Self::Linear => s,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum RowSource {
    /// Max over bins `start..end`.
    Max { start: usize, end: usize },
    /// `db[i] + t·(db[i + 1] − db[i])`.
    Lerp { i: usize, t: f32 },
}

/// Row 0 is `f_min` (bottom), row `rows - 1` is `f_max`. A row covering several bins takes
/// their maximum; a row narrower than a bin interpolates linearly. Allocation-free `map`.
pub struct ColumnMapper {
    scale: FreqScale,
    s_min: f32,
    step: f32,
    sources: Vec<RowSource>,
}

impl ColumnMapper {
    pub fn new(
        scale: FreqScale,
        rows: usize,
        f_min: f32,
        f_max: f32,
        bin_hz: f32,
        bins: usize,
    ) -> Self {
        let s_min = scale.to_scale(f_min);
        let step = if rows > 1 {
            (scale.to_scale(f_max) - s_min) / (rows - 1) as f32
        } else {
            0.0
        };
        let mut mapper = Self {
            scale,
            s_min,
            step,
            sources: Vec::with_capacity(rows),
        };
        let last = bins.saturating_sub(1);
        for r in 0..rows {
            let r = r as f32;
            // Bins whose center lies in [lo, hi): the band from scale position r−0.5 to r+0.5.
            let lo = (mapper.freq_of_row(r - 0.5) / bin_hz).ceil().max(0.0) as usize;
            let hi = ((mapper.freq_of_row(r + 0.5) / bin_hz).ceil().max(0.0) as usize).min(bins);
            let source = if hi > lo {
                RowSource::Max { start: lo, end: hi }
            } else {
                let x = (mapper.freq_of_row(r) / bin_hz).clamp(0.0, last as f32);
                let i = (x as usize).min(last.saturating_sub(1));
                RowSource::Lerp { i, t: x - i as f32 }
            };
            mapper.sources.push(source);
        }
        mapper
    }

    pub fn rows(&self) -> usize {
        self.sources.len()
    }

    /// `db.len() == bins`, `out.len() == rows`.
    pub fn map(&self, db: &[f32], out: &mut [f32]) {
        for (o, source) in out.iter_mut().zip(&self.sources) {
            *o = match *source {
                RowSource::Max { start, end } => {
                    db[start..end].iter().copied().fold(f32::MIN, f32::max)
                }
                RowSource::Lerp { i, t } => {
                    let next = db[(i + 1).min(db.len() - 1)];
                    db[i] + t * (next - db[i])
                }
            };
        }
    }

    /// Fractional row (0..rows) where `freq_hz` sits, for axis labels.
    pub fn row_of_freq(&self, freq_hz: f32) -> f32 {
        (self.scale.to_scale(freq_hz) - self.s_min) / self.step
    }

    /// Center frequency of a fractional row.
    pub fn freq_of_row(&self, row: f32) -> f32 {
        self.scale.to_hz(self.s_min + row * self.step)
    }
}
