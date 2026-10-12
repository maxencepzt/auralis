//! Fundamental frequency detection (YIN), shared by the spectrum label, the oscilloscope
//! trigger and the tuner.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pitch {
    pub freq_hz: f32,
    /// 0..1, 1 = perfectly periodic (1 − YIN's normalized difference at the chosen lag).
    pub clarity: f32,
}

/// YIN with an FFT-based difference function (O(n log n)), allocation-free after `new`.
pub struct Yin {}

impl Yin {
    /// `window` samples per detection; must cover at least two periods of `min_hz`.
    pub fn new(sample_rate: f32, window: usize, min_hz: f32, max_hz: f32) -> Self {
        let _ = (sample_rate, window, min_hz, max_hz);
        unimplemented!("contract stub")
    }

    pub fn window(&self) -> usize {
        unimplemented!("contract stub")
    }

    /// `frame.len() == window()`. `None` for silence, noise or out-of-range pitch.
    pub fn detect(&mut self, frame: &[f32]) -> Option<Pitch> {
        let _ = frame;
        unimplemented!("contract stub")
    }
}
