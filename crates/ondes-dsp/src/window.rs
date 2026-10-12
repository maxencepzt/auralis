//! FFT analysis windows.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowKind {
    #[default]
    Hann,
    BlackmanHarris,
    FlatTop,
}

/// Periodic window of length `n`. Allocates; call only when settings change.
pub fn coefficients(kind: WindowKind, n: usize) -> Vec<f32> {
    let _ = (kind, n);
    unimplemented!("contract stub")
}
