use auralis_dsp::pitch::{Algorithm, PitchDetector, harmonic_levels};
use auralis_dsp::spectrum::{FLOOR_DB, SpectrumAnalyzer};
use auralis_dsp::window::WindowKind;
use std::f64::consts::TAU;

const RATE: f32 = 48_000.0;
const ALGORITHMS: [Algorithm; 3] = [
    Algorithm::Yin,
    Algorithm::Autocorrelation,
    Algorithm::FftPeak,
];

/// Sum of sines given as (frequency, amplitude), computed in f64.
fn tones(partials: &[(f32, f32)], len: usize) -> Vec<f32> {
    (0..len)
        .map(|n| {
            let t = n as f64 / f64::from(RATE);
            let s: f64 = partials
                .iter()
                .map(|&(f, a)| f64::from(a) * (TAU * f64::from(f) * t + 0.3).sin())
                .sum();
            s as f32
        })
        .collect()
}

/// Band-limited sawtooth: every harmonic below 20 kHz at 1/k.
fn sawtooth(freq: f32, len: usize) -> Vec<f32> {
    let partials: Vec<(f32, f32)> = (1..=(20_000.0 / freq) as usize)
        .map(|k| (freq * k as f32, 0.3 / k as f32))
        .collect();
    tones(&partials, len)
}

/// The FFT peak needs a long window for cent accuracy at low pitch.
fn detector(algorithm: Algorithm) -> PitchDetector {
    let window = match algorithm {
        Algorithm::FftPeak => 16384,
        _ => 4096,
    };
    PitchDetector::new(algorithm, RATE, window, 30.0, 4000.0)
}

fn tolerance_cents(algorithm: Algorithm) -> f32 {
    match algorithm {
        Algorithm::FftPeak => 3.0,
        _ => 1.0,
    }
}

fn assert_pitch(algorithm: Algorithm, frame: &[f32], expected: f32) {
    let mut d = detector(algorithm);
    let p = d.detect(frame).expect("pitch expected");
    let cents = 1200.0 * (p.freq_hz / expected).log2();
    assert!(
        cents.abs() < tolerance_cents(algorithm),
        "{algorithm:?} {expected} Hz: got {} ({cents} cents)",
        p.freq_hz
    );
    assert!(p.clarity > 0.9, "{algorithm:?} clarity {}", p.clarity);
}

#[test]
fn window_is_kept() {
    for algorithm in ALGORITHMS {
        assert_eq!(
            PitchDetector::new(algorithm, RATE, 2048, 30.0, 4000.0).window(),
            2048
        );
    }
}

#[test]
fn sines_are_accurate() {
    for algorithm in ALGORITHMS {
        let window = detector(algorithm).window();
        for f in [110.0, 440.0] {
            assert_pitch(algorithm, &tones(&[(f, 0.5)], window), f);
        }
    }
}

#[test]
fn sawtooth_has_no_octave_error() {
    for algorithm in ALGORITHMS {
        let window = detector(algorithm).window();
        assert_pitch(algorithm, &sawtooth(110.0, window), 110.0);
    }
}

#[test]
fn fft_peak_returns_a_weak_fundamental() {
    let frame = tones(&[(110.0, 0.1), (220.0, 0.5), (330.0, 0.2)], 16384);
    let p = detector(Algorithm::FftPeak).detect(&frame).unwrap();
    assert!((p.freq_hz - 110.0).abs() < 0.5, "{p:?}");
}

#[test]
fn silence_has_no_pitch() {
    for algorithm in ALGORITHMS {
        let mut d = detector(algorithm);
        assert_eq!(d.detect(&vec![0.0; d.window()]), None, "{algorithm:?}");
    }
}

#[test]
fn harmonic_levels_match_the_spectrum() {
    let size = 8192;
    let amplitudes = [0.5, 0.25, 0.1];
    let partials: Vec<(f32, f32)> = amplitudes
        .iter()
        .enumerate()
        .map(|(k, &a)| (440.0 * (k + 1) as f32, a))
        .collect();
    let mut fft = SpectrumAnalyzer::new(size, WindowKind::FlatTop);
    let mut power = vec![0.0; fft.bins()];
    fft.process(&tones(&partials, size), &mut power);

    let mut levels = [0.0; 4];
    harmonic_levels(&power, RATE / size as f32, 440.0, &mut levels);
    for (level, a) in levels.iter().zip(amplitudes) {
        let expected = 20.0 * a.log10();
        assert!((level - expected).abs() < 0.5, "{levels:?}");
    }
    assert!(levels[3] < -100.0, "{levels:?}");

    // 3 × 10 kHz is above Nyquist.
    harmonic_levels(&power, RATE / size as f32, 10_000.0, &mut levels);
    assert_eq!(levels[2], FLOOR_DB);
    assert_eq!(levels[3], FLOOR_DB);
}
