//! FFT analysis windows.

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowKind {
    #[default]
    Hann,
    BlackmanHarris,
    FlatTop,
}

/// Periodic window of length `n`. Allocates; call only when settings change.
pub fn coefficients(kind: WindowKind, n: usize) -> Vec<f32> {
    // Cosine-sum terms: w[i] = Σ (−1)^k a_k cos(2πki/n).
    let a: &[f64] = match kind {
        WindowKind::Hann => &[0.5, 0.5],
        WindowKind::BlackmanHarris => &[0.35875, 0.48829, 0.14128, 0.01168],
        // Common 5-term flat-top (MATLAB flattopwin): scalloping loss < 0.02 dB.
        WindowKind::FlatTop => &[
            0.215_578_95,
            0.416_631_58,
            0.277_263_158,
            0.083_578_947,
            0.006_947_368,
        ],
    };
    (0..n)
        .map(|i| {
            let x = std::f64::consts::TAU * i as f64 / n as f64;
            let w: f64 = a
                .iter()
                .enumerate()
                .map(|(k, ak)| (-1f64).powi(k as i32) * ak * (k as f64 * x).cos())
                .sum();
            w as f32
        })
        .collect()
}
