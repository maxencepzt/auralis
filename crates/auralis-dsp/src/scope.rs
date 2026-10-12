//! Oscilloscope helpers: trigger search, window resampling, waveform statistics.

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
    let latest = samples.len().checked_sub(window)?;
    // Upward crossings, latest first, as (fractional index, slope).
    let mut crossings = (0..latest).rev().filter_map(|i| {
        let (a, b) = (samples[i], samples[i + 1]);
        (a < level && b >= level).then(|| (i as f64 + f64::from((level - a) / (b - a)), b - a))
    });
    match (trigger, period) {
        (Trigger::Free, _) => None,
        (Trigger::Note, Some(period)) => {
            let earliest = latest as f64 - f64::from(period);
            crossings
                .take_while(|&(t, _)| t >= earliest)
                .max_by(|x, y| x.1.total_cmp(&y.1))
                .map(|(t, _)| t)
        }
        _ => crossings.next().map(|(t, _)| t),
    }
}

/// Linear interpolation of `samples` over `[start, start + len)` onto `out.len()` evenly
/// spaced points. Indices outside `samples` clamp to the ends.
pub fn resample_window(samples: &[f32], start: f64, len: f64, out: &mut [f32]) {
    let Some(last) = samples.len().checked_sub(1) else {
        out.fill(0.0);
        return;
    };
    let step = len / out.len() as f64;
    for (j, o) in out.iter_mut().enumerate() {
        let x = (start + j as f64 * step).clamp(0.0, last as f64);
        let i = (x as usize).min(last.saturating_sub(1));
        let next = (i + 1).min(last);
        *o = samples[i] + (samples[next] - samples[i]) * (x - i as f64) as f32;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct WaveStats {
    /// Max minus min, linear.
    pub peak_to_peak: f32,
    /// Mean value (DC offset), linear.
    pub dc: f32,
}

pub fn wave_stats(samples: &[f32]) -> WaveStats {
    if samples.is_empty() {
        return WaveStats::default();
    }
    let (min, max) = samples
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), &s| (lo.min(s), hi.max(s)));
    let sum: f64 = samples.iter().map(|&s| f64::from(s)).sum();
    WaveStats {
        peak_to_peak: max - min,
        dc: (sum / samples.len() as f64) as f32,
    }
}
