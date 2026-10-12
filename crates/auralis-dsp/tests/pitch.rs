use auralis_dsp::notes::{Notation, midi_to_hz, nearest_note, note_name, octave, pitch_class};
use auralis_dsp::pitch::Yin;
use std::f32::consts::TAU;

const RATE: f32 = 48_000.0;

fn sine(freq: f32, len: usize) -> Vec<f32> {
    (0..len)
        .map(|n| 0.5 * (TAU * freq * n as f32 / RATE).sin())
        .collect()
}

/// Band-limited sawtooth: every harmonic below 20 kHz at 1/k.
fn sawtooth(freq: f32, len: usize) -> Vec<f32> {
    let harmonics = (20_000.0 / freq) as usize;
    (0..len)
        .map(|n| {
            let t = n as f64 / f64::from(RATE);
            let s: f64 = (1..=harmonics)
                .map(|k| (std::f64::consts::TAU * f64::from(freq) * k as f64 * t).sin() / k as f64)
                .sum();
            (0.3 * s) as f32
        })
        .collect()
}

fn cents(measured: f32, expected: f32) -> f32 {
    1200.0 * (measured / expected).log2()
}

fn assert_pitch(yin: &mut Yin, frame: &[f32], expected: f32) {
    let p = yin.detect(frame).expect("pitch expected");
    let c = cents(p.freq_hz, expected);
    assert!(
        c.abs() < 1.0,
        "{expected} Hz: got {} ({c} cents)",
        p.freq_hz
    );
    assert!(p.clarity > 0.9, "clarity {}", p.clarity);
}

#[test]
fn sine_110_hz_is_la2() {
    for window in [2048, 4096] {
        let mut yin = Yin::new(RATE, window, 30.0, 4000.0);
        assert_eq!(yin.window(), window);
        let frame = sine(110.0, window);
        assert_pitch(&mut yin, &frame, 110.0);
        let f = yin.detect(&frame).unwrap().freq_hz;
        assert_eq!(
            note_name(nearest_note(f, 440.0).midi, Notation::French),
            "La2"
        );
    }
}

#[test]
fn sawtooth_has_no_octave_error() {
    let mut yin = Yin::new(RATE, 2048, 30.0, 4000.0);
    assert_pitch(&mut yin, &sawtooth(110.0, 2048), 110.0);
}

#[test]
fn frequencies_across_the_range() {
    let mut yin = Yin::new(RATE, 4096, 30.0, 4000.0);
    for f in [41.2, 440.0, 1000.0, 3000.0] {
        assert_pitch(&mut yin, &sine(f, 4096), f);
        assert_pitch(&mut yin, &sawtooth(f, 4096), f);
    }
}

#[test]
fn silence_has_no_pitch() {
    let mut yin = Yin::new(RATE, 2048, 30.0, 4000.0);
    assert_eq!(yin.detect(&[0.0; 2048]), None);
    // −80 dBFS sine: below the silence gate.
    let quiet: Vec<f32> = sine(440.0, 2048).iter().map(|s| s * 2e-4).collect();
    assert_eq!(yin.detect(&quiet), None);
}

#[test]
fn white_noise_has_no_clear_pitch() {
    let mut yin = Yin::new(RATE, 2048, 30.0, 4000.0);
    let mut state = 0x1234_5678_u32;
    let noise: Vec<f32> = (0..2048)
        .map(|_| {
            // xorshift32
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32 - 0.5
        })
        .collect();
    if let Some(p) = yin.detect(&noise) {
        assert!(p.clarity < 0.5, "{p:?}");
    }
}

#[test]
fn out_of_range_pitch_is_rejected() {
    let mut yin = Yin::new(RATE, 2048, 80.0, 1000.0);
    assert_eq!(yin.detect(&sine(50.0, 2048)), None);
}

#[test]
fn a4_is_midi_69() {
    let n = nearest_note(440.0, 440.0);
    assert_eq!(n.midi, 69);
    assert!(n.cents.abs() < 1e-3);
    assert!((n.target_hz - 440.0).abs() < 1e-3);
    assert_eq!(note_name(69, Notation::French), "La4");
    assert_eq!(note_name(69, Notation::English), "A4");
}

#[test]
fn note_names() {
    assert_eq!(
        note_name(nearest_note(261.63, 440.0).midi, Notation::French),
        "Do4"
    );
    assert_eq!(
        note_name(nearest_note(466.16, 440.0).midi, Notation::French),
        "La#4"
    );
    assert_eq!(
        note_name(nearest_note(466.16, 440.0).midi, Notation::English),
        "A#4"
    );
    assert_eq!(note_name(64, Notation::French), "Mi4");
    assert_eq!(note_name(62, Notation::French), "Ré4");
    assert_eq!(pitch_class(71, Notation::English), "B");
    assert_eq!(octave(60), 4);
    assert_eq!(octave(59), 3);
}

#[test]
fn reference_pitch_shifts_names() {
    let n = nearest_note(415.0, 415.0);
    assert_eq!(n.midi, 69);
    assert!(n.cents.abs() < 1e-3);
    // 440 Hz with La4 = 415: one semitone up, La#4.
    let n = nearest_note(440.0, 415.0);
    assert_eq!(note_name(n.midi, Notation::French), "La#4");
    assert!(n.cents.abs() < 2.0, "{}", n.cents);
    assert!((midi_to_hz(69.0, 415.0) - 415.0).abs() < 1e-3);
}

#[test]
fn cents_sign() {
    let n = nearest_note(450.0, 440.0);
    assert_eq!(n.midi, 69);
    assert!((n.cents - 38.9).abs() < 0.1, "{}", n.cents);
    let n = nearest_note(430.0, 440.0);
    assert!((n.cents + 39.8).abs() < 0.1, "{}", n.cents);
    for f in [20.0, 55.5, 123.4, 999.0, 7777.0] {
        let c = nearest_note(f, 440.0).cents;
        assert!((-50.0..=50.0).contains(&c), "{f}: {c}");
    }
}

#[test]
fn negative_midi_does_not_panic() {
    assert_eq!(octave(-1), -2);
    assert_eq!(pitch_class(-1, Notation::French), "Si");
    assert_eq!(note_name(-12, Notation::English), "C-2");
    let _ = nearest_note(1.0, 440.0);
    let _ = nearest_note(0.0, 440.0);
}
