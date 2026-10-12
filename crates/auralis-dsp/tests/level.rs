use auralis_dsp::level::{Ballistics, MeanSquare, peak, rms, to_db};
use std::f32::consts::TAU;

fn sine(freq: f32, amplitude: f32, rate: f32, seconds: f32) -> Vec<f32> {
    (0..(rate * seconds) as usize)
        .map(|n| amplitude * (TAU * freq * n as f32 / rate).sin())
        .collect()
}

#[test]
fn sine_at_minus_20_dbfs_peak_has_rms_at_minus_23_01() {
    let amplitude = 10f32.powf(-20.0 / 20.0);
    let s = sine(1000.0, amplitude, 48_000.0, 1.0);
    assert!((to_db(peak(&s)) + 20.0).abs() < 0.01);
    assert!(
        (to_db(rms(&s)) + 23.0103).abs() < 0.01,
        "{}",
        to_db(rms(&s))
    );
}

#[test]
fn smoothed_mean_square_converges_to_block_rms() {
    let s = sine(1000.0, 0.5, 48_000.0, 2.0);
    let mut ms = MeanSquare::new(0.3, 48_000.0);
    for block in s.as_chunks::<256>().0 {
        ms.push_block(block);
    }
    assert!((to_db(ms.rms()) - to_db(rms(&s))).abs() < 0.05);
}

#[test]
fn mean_square_is_independent_of_block_sizes() {
    let s = sine(1000.0, 0.5, 48_000.0, 0.5);
    let (mut even, mut ragged) = (
        MeanSquare::new(0.3, 48_000.0),
        MeanSquare::new(0.3, 48_000.0),
    );
    for block in s.chunks(240) {
        even.push_block(block);
    }
    // Uneven sizes, like a 480-frame callback drained without waiting for whole hops.
    let mut rest = &s[..];
    for n in [100, 380, 17, 463, 240].iter().cycle() {
        let (head, tail) = rest.split_at((*n).min(rest.len()));
        ragged.push_block(head);
        rest = tail;
        if rest.is_empty() {
            break;
        }
    }
    assert!((to_db(even.rms()) - to_db(ragged.rms())).abs() < 0.05);
}

#[test]
fn silence_is_floored() {
    assert_eq!(to_db(0.0), auralis_dsp::level::SILENCE_DB);
}

#[test]
fn ballistics_rise_instantly_and_fall_at_set_rate() {
    let mut b = Ballistics::new(12.0);
    assert_eq!(b.update(-6.0, 0.016), -6.0);
    // Signal vanishes: after 0.5 s the display has fallen 6 dB.
    let mut v = 0.0;
    for _ in 0..50 {
        v = b.update(-120.0, 0.01);
    }
    assert!((v + 12.0).abs() < 1e-3, "{v}");
}
