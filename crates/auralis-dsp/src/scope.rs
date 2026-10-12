//! Oscilloscope helpers: trigger search, window resampling, waveform statistics.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Trigger {
    /// Locked on the detected period so a periodic wave stands still.
    #[default]
    Note,
    RisingEdge,
    /// No trigger: the window simply shows the newest samples.
    Free,
}

/// Fractional index in `samples` (oldest first, newest last) where a display window of
/// `window` samples should start, or `None` when nothing triggers (the caller then shows the
/// newest `window` samples). The window must fit: `start + window <= samples.len()`.
///
/// - `RisingEdge`: the latest upward crossing of `level` that leaves room for the window,
///   interpolated between the two samples around it.
/// - `Note` with `period` (in samples): among the upward crossings of `level` within the last
///   period before the latest possible start, the one with the steepest slope, so the same
///   point of the waveform is picked every period. Falls back to `RisingEdge` without a period.
/// - `Free`: always `None`.
pub fn trigger_start(
    samples: &[f32],
    window: usize,
    trigger: Trigger,
    level: f32,
    period: Option<f32>,
) -> Option<f64> {
    let _ = (samples, window, trigger, level, period);
    unimplemented!("contract stub")
}

/// Linear interpolation of `samples` over `[start, start + len)` onto `out.len()` evenly
/// spaced points. Indices outside `samples` clamp to the ends.
pub fn resample_window(samples: &[f32], start: f64, len: f64, out: &mut [f32]) {
    let _ = (samples, start, len, out);
    unimplemented!("contract stub")
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct WaveStats {
    /// Max minus min, linear.
    pub peak_to_peak: f32,
    /// Mean value (DC offset), linear.
    pub dc: f32,
}

pub fn wave_stats(samples: &[f32]) -> WaveStats {
    let _ = samples;
    unimplemented!("contract stub")
}
