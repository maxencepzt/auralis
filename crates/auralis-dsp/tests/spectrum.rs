use auralis_dsp::spectrum::{
    Averager, FLOOR_DB, LogResampler, OctaveSmoother, PeakHold, SpectrumAnalyzer, apply_slope_db,
    power_to_db,
};
use auralis_dsp::window::{WindowKind, coefficients};
use std::f64::consts::TAU;

const RATE: f32 = 48_000.0;
const SIZES: [usize; 4] = [2048, 4096, 8192, 16384];
const WINDOWS: [WindowKind; 3] = [
    WindowKind::Hann,
    WindowKind::BlackmanHarris,
    WindowKind::FlatTop,
];

// Computed in f64 so the test signal itself does not limit level accuracy.
fn sine(freq: f32, amplitude: f32, len: usize) -> Vec<f32> {
    (0..len)
        .map(|n| {
            let phase = TAU * f64::from(freq) * n as f64 / f64::from(RATE) + 0.3;
            (f64::from(amplitude) * phase.sin()) as f32
        })
        .collect()
}

fn analyze(frame: &[f32], window: WindowKind) -> Vec<f32> {
    let mut fft = SpectrumAnalyzer::new(frame.len(), window);
    let mut power = vec![0.0; fft.bins()];
    fft.process(frame, &mut power);
    power
}

fn argmax(v: &[f32]) -> usize {
    (0..v.len()).fold(0, |best, i| if v[i] > v[best] { i } else { best })
}

#[test]
fn windows_are_periodic_and_peak_at_center() {
    for kind in WINDOWS {
        let w = coefficients(kind, 1024);
        assert_eq!(w.len(), 1024);
        assert!((w[512] - 1.0).abs() < 1e-3, "{kind:?} {}", w[512]);
        // Periodic form: symmetric around n/2, w[1] == w[n-1].
        assert!((w[1] - w[1023]).abs() < 1e-6, "{kind:?}");
    }
    assert!(coefficients(WindowKind::Hann, 1024)[0].abs() < 1e-6);
}

#[test]
fn sine_1khz_peaks_in_the_right_bin() {
    for size in SIZES {
        let bin_hz = RATE / size as f32;
        let s = sine(1000.0, 0.5, size);
        for window in WINDOWS {
            let power = analyze(&s, window);
            assert_eq!(power.len(), size / 2 + 1);
            let peak = argmax(&power) as f32;
            assert!(
                (peak - 1000.0 / bin_hz).abs() <= 1.0,
                "{size} {window:?}: bin {peak}"
            );
        }
    }
}

#[test]
fn flat_top_reads_sine_level_at_any_frequency() {
    let amplitude = 10f32.powf(-20.0 / 20.0);
    for size in SIZES {
        let power = analyze(&sine(1234.5, amplitude, size), WindowKind::FlatTop);
        let db = 10.0 * power[argmax(&power)].log10();
        assert!((db + 20.0).abs() < 0.1, "{size}: {db}");
    }
}

#[test]
fn hann_and_blackman_harris_read_sine_level_on_bin_center() {
    let amplitude = 10f32.powf(-20.0 / 20.0);
    for size in SIZES {
        let freq = 43.0 * RATE / size as f32;
        for window in [WindowKind::Hann, WindowKind::BlackmanHarris] {
            let power = analyze(&sine(freq, amplitude, size), window);
            let db = 10.0 * power[43].log10();
            assert_eq!(argmax(&power), 43);
            assert!((db + 20.0).abs() < 0.1, "{size} {window:?}: {db}");
        }
    }
}

#[test]
fn dc_reads_its_squared_value() {
    let power = analyze(&[0.5; 4096], WindowKind::Hann);
    assert!((power[0] - 0.25).abs() < 1e-3, "{}", power[0]);
}

/// Seeded white noise (xorshift32) filtered by Paul Kellet's refined pink filter.
fn pink_noise(len: usize) -> Vec<f32> {
    let mut state = 0x1234_5678u32;
    let mut b = [0.0f32; 7];
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let white = state as f32 / u32::MAX as f32 * 2.0 - 1.0;
            b[0] = 0.99886 * b[0] + white * 0.0555179;
            b[1] = 0.99332 * b[1] + white * 0.0750759;
            b[2] = 0.96900 * b[2] + white * 0.153_852;
            b[3] = 0.86650 * b[3] + white * 0.3104856;
            b[4] = 0.55000 * b[4] + white * 0.5329522;
            b[5] = -0.7616 * b[5] - white * 0.0168980;
            let pink = b.iter().sum::<f32>() + white * 0.5362;
            b[6] = white * 0.115926;
            pink * 0.1
        })
        .collect()
}

#[test]
fn pink_noise_is_flat_with_third_octave_smoothing_and_3db_slope() {
    let size = 8192;
    let frames = 300;
    let noise = pink_noise(size * frames);
    let mut fft = SpectrumAnalyzer::new(size, WindowKind::Hann);
    let bins = fft.bins();
    let bin_hz = RATE / size as f32;

    let mut power = vec![0.0; bins];
    let mut mean = vec![0.0; bins];
    for frame in noise.chunks_exact(size) {
        fft.process(frame, &mut power);
        for (m, p) in mean.iter_mut().zip(&power) {
            *m += p / frames as f32;
        }
    }
    let mut smoothed = vec![0.0; bins];
    OctaveSmoother::new(bins, bin_hz, 3.0).apply(&mean, &mut smoothed);
    let mut db = vec![0.0; bins];
    power_to_db(&smoothed, &mut db);
    apply_slope_db(&mut db, bin_hz, 3.0);

    let range = &db[(50.0 / bin_hz) as usize..=(15_000.0 / bin_hz) as usize];
    let max = range.iter().fold(f32::MIN, |a, &b| a.max(b));
    let min = range.iter().fold(f32::MAX, |a, &b| a.min(b));
    assert!(max - min <= 2.0, "spread {} dB", max - min);
}

#[test]
fn octave_smoother_keeps_flat_spectra_and_spreads_a_spike() {
    let bins = 4097;
    let mut out = vec![0.0; bins];
    let mut smoother = OctaveSmoother::new(bins, 5.859375, 3.0);
    smoother.apply(&vec![2.0; bins], &mut out);
    assert!(out.iter().all(|&v| (v - 2.0).abs() < 1e-5));

    let mut spike = vec![0.0; bins];
    spike[1000] = 1.0;
    smoother.apply(&spike, &mut out);
    // A 1/3 octave band around bin 1000 is ~231 bins wide.
    assert!(out[1000] > 0.0 && out[1000] < 0.01, "{}", out[1000]);
    assert!(out[950] > 0.0 && out[1050] > 0.0);
    assert_eq!(out[800], 0.0);
    // Narrow bands at low frequencies still include the bin itself.
    spike[1000] = 0.0;
    spike[3] = 1.0;
    smoother.apply(&spike, &mut out);
    assert_eq!(out[3], 1.0);
}

#[test]
fn power_to_db_floors_silence() {
    let mut out = [0.0; 3];
    power_to_db(&[1.0, 0.01, 0.0], &mut out);
    assert_eq!(out, [0.0, -20.0, FLOOR_DB]);
}

#[test]
fn slope_is_zero_at_1khz_and_leaves_dc() {
    let bin_hz = 250.0;
    let mut db = [0.0; 9];
    apply_slope_db(&mut db, bin_hz, 3.0);
    assert_eq!(db[0], 0.0);
    assert!(db[4].abs() < 1e-6);
    assert!((db[8] - 3.0).abs() < 1e-5);
    assert!((db[2] + 3.0).abs() < 1e-5);
}

#[test]
fn averager_converges_and_zero_time_constant_passes_through() {
    let mut avg = Averager::new(2, 0.1, 0.1);
    avg.push(&[1.0, 4.0], 0.01);
    // First push initializes directly.
    assert_eq!(avg.values(), &[1.0, 4.0]);
    for _ in 0..100 {
        avg.push(&[3.0, 0.0], 0.01);
    }
    // After 10 time constants the residue is e^-10 of the step.
    assert!((avg.values()[0] - 3.0).abs() < 1e-3);
    assert!(avg.values()[1] < 1e-3);
    avg.push(&[5.0, 0.0], 0.01);
    let alpha = 1.0 - (-0.1f32).exp();
    assert!((avg.values()[0] - (3.0 + alpha * 2.0)).abs() < 1e-3);

    avg.reset();
    avg.push(&[7.0, 7.0], 0.01);
    assert_eq!(avg.values(), &[7.0, 7.0]);

    let mut pass = Averager::new(1, 0.0, 0.0);
    pass.push(&[1.0], 0.01);
    pass.push(&[9.0], 0.01);
    assert_eq!(pass.values(), &[9.0]);
}

#[test]
fn averager_rises_fast_and_falls_slowly() {
    let mut avg = Averager::new(1, 0.01, 1.0);
    avg.push(&[1.0], 0.005);
    // Rise: 100 ms is 10 attack time constants.
    for _ in 0..20 {
        avg.push(&[100.0], 0.005);
    }
    assert!((avg.values()[0] - 100.0).abs() < 0.1);
    // Fall: 100 ms is a tenth of the release time constant.
    for _ in 0..20 {
        avg.push(&[0.0], 0.005);
    }
    let expected = 100.0 * (-0.1f32).exp();
    assert!(
        (avg.values()[0] - expected).abs() < 0.5,
        "{}",
        avg.values()[0]
    );
}

#[test]
fn averager_uses_the_real_interval() {
    // One push of 20 ms equals two pushes of 10 ms.
    let (mut a, mut b) = (Averager::new(1, 0.05, 0.05), Averager::new(1, 0.05, 0.05));
    a.push(&[0.0], 0.01);
    b.push(&[0.0], 0.01);
    a.push(&[1.0], 0.02);
    b.push(&[1.0], 0.01);
    b.push(&[1.0], 0.01);
    assert!((a.values()[0] - b.values()[0]).abs() < 1e-6);
}

#[test]
fn peak_hold_holds_then_releases_linearly() {
    let mut hold = PeakHold::new(1);
    assert_eq!(hold.values(), &[FLOOR_DB]);
    hold.push(&[-10.0], 0.01, 0.0);
    for _ in 0..100 {
        hold.push(&[-60.0], 0.01, 0.0);
    }
    assert_eq!(hold.values(), &[-10.0]);

    // 20 dB/s for 0.5 s: down 10 dB.
    for _ in 0..50 {
        hold.push(&[-60.0], 0.01, 20.0);
    }
    assert!(
        (hold.values()[0] + 20.0).abs() < 1e-3,
        "{}",
        hold.values()[0]
    );
    // Never below the live signal.
    for _ in 0..1000 {
        hold.push(&[-60.0], 0.01, 20.0);
    }
    assert_eq!(hold.values(), &[-60.0]);

    hold.reset();
    assert_eq!(hold.values(), &[FLOOR_DB]);
}

#[test]
fn log_resampler_places_peaks_and_max_pools_high_bins() {
    let (bins, bin_hz) = (4097, 5.859375);
    let points = 1000;
    let rs = LogResampler::new(points, 20.0, 20_000.0, bin_hz, bins);
    assert!((rs.freq_of_point(0) - 20.0).abs() < 1e-3);
    assert!((rs.freq_of_point(points - 1) - 20_000.0).abs() < 0.1);
    let mut out = vec![0.0; points];

    let nearest = |f: f32| {
        (0..points)
            .min_by(|&a, &b| {
                let da = (rs.freq_of_point(a) / f).ln().abs();
                let db = (rs.freq_of_point(b) / f).ln().abs();
                da.total_cmp(&db)
            })
            .unwrap()
    };

    // 1 kHz peak lands on the point nearest 1 kHz.
    let mut db = vec![-100.0; bins];
    let k = (1000.0 / bin_hz).round() as usize;
    db[k] = 0.0;
    rs.resample(&db, &mut out);
    assert_eq!(argmax(&out), nearest(1000.0));
    assert_eq!(out[argmax(&out)], 0.0);

    // High range: several bins per point, a lone spike survives (max, not mean).
    for k in [2000, 2001, 2002, 2003, 3000] {
        let mut db = vec![-100.0; bins];
        db[k] = -6.0;
        rs.resample(&db, &mut out);
        assert_eq!(out[nearest(k as f32 * bin_hz)], -6.0, "bin {k}");
    }

    // Low range: points between bins are interpolated in dB.
    let ramp: Vec<f32> = (0..bins).map(|k| -(k as f32)).collect();
    rs.resample(&ramp, &mut out);
    for (i, &v) in out.iter().enumerate().take(10) {
        let expected = -rs.freq_of_point(i) / bin_hz;
        assert!((v - expected).abs() < 1e-3, "{i}: {v}");
    }
}
