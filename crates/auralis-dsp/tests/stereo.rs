use auralis_dsp::stereo::{BandSplitter, StereoMeter, mid_side};
use std::f32::consts::TAU;

const RATE: f32 = 48_000.0;

fn sine(freq: f32, amplitude: f32, seconds: f32) -> Vec<f32> {
    (0..(RATE * seconds) as usize)
        .map(|n| amplitude * (TAU * freq * n as f32 / RATE).sin())
        .collect()
}

/// Uniform white noise in −0.5..0.5 (xorshift32), reproducible per seed.
fn noise(seed: u32, seconds: f32) -> Vec<f32> {
    let mut x = seed;
    (0..(RATE * seconds) as usize)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as f32 / u32::MAX as f32 - 0.5
        })
        .collect()
}

fn meter(left: &[f32], right: &[f32]) -> StereoMeter {
    let mut m = StereoMeter::new(0.3, RATE);
    for (l, r) in left.chunks(480).zip(right.chunks(480)) {
        m.push(l, r);
    }
    m
}

fn neg(s: &[f32]) -> Vec<f32> {
    s.iter().map(|x| -x).collect()
}

fn energy(s: &[f32]) -> f64 {
    s.iter().map(|&x| f64::from(x) * f64::from(x)).sum()
}

#[test]
fn mid_side_is_half_sum_and_half_difference() {
    let (mut m, mut s) = ([0.0; 2], [0.0; 2]);
    mid_side(&[1.0, 0.5], &[0.0, 0.5], &mut m, &mut s);
    assert_eq!((m, s), ([0.5, 0.5], [0.5, 0.0]));
}

#[test]
fn correlation_of_identical_opposite_and_independent_channels() {
    let s = sine(1000.0, 0.5, 1.0);
    assert!((meter(&s, &s).correlation() - 1.0).abs() < 1e-3);
    assert!((meter(&s, &neg(&s)).correlation() + 1.0).abs() < 1e-3);
    let c = meter(&noise(1, 2.0), &noise(2, 2.0)).correlation();
    assert!(c.abs() < 0.1, "{c}");
}

#[test]
fn balance_follows_channel_energies() {
    let s = sine(1000.0, 0.5, 1.0);
    let silent = vec![0.0; s.len()];
    assert!((meter(&s, &silent).balance() + 1.0).abs() < 1e-3);
    assert!((meter(&silent, &s).balance() - 1.0).abs() < 1e-3);
    assert!(meter(&s, &s).balance().abs() < 1e-3);
}

#[test]
fn width_of_mono_out_of_phase_and_independent_channels() {
    let s = sine(1000.0, 0.5, 1.0);
    assert!(meter(&s, &s).width().abs() < 1e-3);
    assert!((meter(&s, &neg(&s)).width() - 1.0).abs() < 1e-3);
    let w = meter(&noise(1, 2.0), &noise(2, 2.0)).width();
    assert!((w - 0.5).abs() < 0.05, "{w}");
}

#[test]
fn silence_and_sub_threshold_noise_read_zero() {
    let quiet: Vec<f32> = noise(3, 1.0).iter().map(|x| x * 1e-5).collect();
    let quiet_r: Vec<f32> = noise(4, 1.0).iter().map(|x| x * 1e-5).collect();
    for m in [meter(&[0.0; 4800], &[0.0; 4800]), meter(&quiet, &quiet_r)] {
        assert_eq!((m.correlation(), m.balance(), m.width()), (0.0, 0.0, 0.0));
    }
    let mut m = meter(&sine(1000.0, 0.5, 1.0), &sine(1000.0, 0.5, 1.0));
    m.reset();
    assert_eq!(m.correlation(), 0.0);
}

/// Fraction of the input energy landing in each band over the last half second.
fn band_fractions(input: &[f32]) -> [f64; 3] {
    let mut splitter = BandSplitter::new(RATE, 200.0, 4000.0);
    let n = input.len();
    let (mut low, mut mid, mut high) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    splitter.process(input, &mut low, &mut mid, &mut high);
    let tail = n - (RATE * 0.5) as usize;
    let total = energy(&input[tail..]);
    [low, mid, high].map(|b| energy(&b[tail..]) / total)
}

#[test]
fn sines_land_in_their_band() {
    assert!(band_fractions(&sine(50.0, 0.5, 1.0))[0] > 0.9);
    assert!(band_fractions(&sine(1000.0, 0.5, 1.0))[1] > 0.9);
    assert!(band_fractions(&sine(10_000.0, 0.5, 1.0))[2] > 0.9);
}

#[test]
fn bands_sum_to_an_all_pass_of_the_input() {
    let x = noise(5, 2.0);
    let n = x.len();
    let (mut low, mut mid, mut high) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    BandSplitter::new(RATE, 200.0, 4000.0).process(&x, &mut low, &mut mid, &mut high);
    let sum: Vec<f32> = (0..n).map(|i| low[i] + mid[i] + high[i]).collect();
    let skip = (RATE * 0.1) as usize;
    let db = 10.0 * (energy(&sum[skip..]) / energy(&x[skip..])).log10();
    assert!(db.abs() < 0.2, "{db} dB");
}

#[test]
fn splitter_output_is_independent_of_block_sizes() {
    let x = noise(6, 0.5);
    let n = x.len();
    let whole = {
        let (mut l, mut m, mut h) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
        BandSplitter::new(RATE, 200.0, 4000.0).process(&x, &mut l, &mut m, &mut h);
        (l, m, h)
    };
    let (mut l, mut m, mut h) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    let mut splitter = BandSplitter::new(RATE, 200.0, 4000.0);
    let mut start = 0;
    for len in [100, 380, 17, 463, 240, 1].iter().cycle() {
        let end = (start + len).min(n);
        splitter.process(
            &x[start..end],
            &mut l[start..end],
            &mut m[start..end],
            &mut h[start..end],
        );
        start = end;
        if start == n {
            break;
        }
    }
    assert_eq!(whole, (l, m, h));
}
