use auralis_dsp::scope::{Trigger, resample_window, trigger_start, wave_stats};
use std::f64::consts::TAU;

const RATE: f64 = 48_000.0;

/// Several upward zero crossings per period, only one of them the steepest.
fn complex_wave(freq: f64, len: usize) -> Vec<f32> {
    (0..len)
        .map(|n| {
            let x = TAU * freq * n as f64 / RATE;
            (0.4 * x.sin() + 0.3 * (2.0 * x + 1.0).sin() + 0.3 * (3.0 * x + 2.0).sin()) as f32
        })
        .collect()
}

fn value_at(samples: &[f32], t: f64) -> f32 {
    let i = t.floor() as usize;
    let frac = (t - i as f64) as f32;
    samples[i] + (samples[i + 1] - samples[i]) * frac
}

#[test]
fn rising_edge_lands_on_the_level() {
    let samples: Vec<f32> = (0..4800)
        .map(|n| (0.5 * (TAU * 440.0 * n as f64 / RATE).sin()) as f32)
        .collect();
    let window = 1000;
    let start = trigger_start(&samples, window, Trigger::RisingEdge, 0.2, None).unwrap();
    assert!(start + window as f64 <= samples.len() as f64);
    assert!((value_at(&samples, start) - 0.2).abs() < 1e-3);
    assert!(samples[start as usize] < 0.2, "upward crossing");
    // The latest one: the next crossing would not leave room for the window.
    assert!(start + RATE / 440.0 > (samples.len() - window) as f64);
    assert_eq!(
        trigger_start(&samples, window, Trigger::Note, 0.2, None),
        Some(start)
    );
}

#[test]
fn note_trigger_picks_the_same_phase_every_time() {
    let freq = 97.3;
    let period = RATE / freq;
    let signal = complex_wave(freq, 20_000);
    let (len, window) = (4096, 1024);
    let mut phase0 = None;
    for offset in [0, 137, 300, 1000, 2345, 5000, 7777, 15_000] {
        let buffer = &signal[offset..offset + len];
        let start = trigger_start(buffer, window, Trigger::Note, 0.0, Some(period as f32)).unwrap();
        assert!(start + window as f64 <= len as f64);
        let phase = ((offset as f64 + start) / period).fract();
        let phase0 = *phase0.get_or_insert(phase);
        let drift = (phase - phase0).abs();
        assert!(
            drift.min(1.0 - drift) < 1e-3,
            "offset {offset}: {phase} vs {phase0}"
        );
    }
}

#[test]
fn free_or_impossible_triggers_give_none() {
    let samples = complex_wave(440.0, 2048);
    assert_eq!(
        trigger_start(&samples, 1024, Trigger::Free, 0.0, None),
        None
    );
    assert_eq!(
        trigger_start(&samples, 2048, Trigger::RisingEdge, 0.0, None),
        None
    );
    assert_eq!(
        trigger_start(&samples, 4096, Trigger::Note, 0.0, Some(109.0)),
        None
    );
    assert_eq!(
        trigger_start(&samples, 1024, Trigger::RisingEdge, 2.0, None),
        None
    );
}

#[test]
fn resample_interpolates_and_clamps() {
    let samples = [0.0, 1.0, 2.0, 3.0];
    let mut out = [0.0; 4];
    resample_window(&samples, 0.5, 2.0, &mut out);
    assert_eq!(out, [0.5, 1.0, 1.5, 2.0]);
    resample_window(&samples, -2.0, 8.0, &mut out);
    assert_eq!(out, [0.0, 0.0, 2.0, 3.0]);
}

#[test]
fn wave_stats_of_an_offset_sine() {
    // 480 Hz: exactly 48 periods.
    let samples: Vec<f32> = (0..4800)
        .map(|n| (0.3 + 0.4 * (TAU * 480.0 * n as f64 / RATE + 0.1).sin()) as f32)
        .collect();
    let stats = wave_stats(&samples);
    assert!((stats.peak_to_peak - 0.8).abs() < 1e-3, "{stats:?}");
    assert!((stats.dc - 0.3).abs() < 1e-3, "{stats:?}");
}
