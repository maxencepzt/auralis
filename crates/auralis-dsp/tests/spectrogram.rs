use auralis_dsp::spectrogram::{ColumnMapper, FreqScale};

const BIN_HZ: f32 = 48_000.0 / 4096.0;
const BINS: usize = 2049;

fn mappers() -> [ColumnMapper; 3] {
    [
        ColumnMapper::new(FreqScale::Log, 512, 20.0, 20_000.0, BIN_HZ, BINS),
        ColumnMapper::new(FreqScale::Mel, 512, 20.0, 20_000.0, BIN_HZ, BINS),
        ColumnMapper::new(FreqScale::Linear, 512, 0.0, 24_000.0, BIN_HZ, BINS),
    ]
}

#[test]
fn row_and_freq_are_inverses() {
    for m in mappers() {
        assert_eq!(m.rows(), 512);
        for f in [20.0, 50.0, 440.0, 1000.0, 12_345.0, 20_000.0] {
            let back = m.freq_of_row(m.row_of_freq(f));
            assert!((back - f).abs() / f < 1e-4, "{f} -> {back}");
        }
    }
}

#[test]
fn row_frequencies_are_increasing() {
    for m in mappers() {
        assert!(m.row_of_freq(m.freq_of_row(0.0)).abs() < 1e-3);
        for r in 1..m.rows() {
            assert!(m.freq_of_row(r as f32) > m.freq_of_row(r as f32 - 1.0));
        }
    }
}

#[test]
fn single_bin_peak_lands_in_its_row() {
    // 1 kHz rows span several bins (max); 50 Hz rows on Log/Mel are narrower than a bin (interp).
    for target in [1000.0, 50.0] {
        let bin = (target / BIN_HZ).round() as usize;
        let mut db = vec![-120.0; BINS];
        db[bin] = 0.0;
        for m in mappers() {
            let mut out = vec![f32::NAN; m.rows()];
            m.map(&db, &mut out);
            let argmax = (0..out.len())
                .max_by(|&a, &b| out[a].total_cmp(&out[b]))
                .unwrap();
            let expected = m.row_of_freq(bin as f32 * BIN_HZ).round() as usize;
            assert_eq!(argmax, expected, "{target} Hz");
            assert!(out[argmax] > -1.0, "{}", out[argmax]);
            assert!(out.iter().all(|v| v.is_finite()));
        }
    }
}

#[test]
fn flat_spectrum_stays_flat() {
    let db = vec![-30.0; BINS];
    for m in mappers() {
        let mut out = vec![0.0; m.rows()];
        m.map(&db, &mut out);
        assert!(out.iter().all(|&v| (v + 30.0).abs() < 1e-4));
    }
}
