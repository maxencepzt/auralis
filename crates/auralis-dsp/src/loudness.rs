//! EBU R128 / ITU-R BS.1770 loudness of a stereo signal, through the `ebur128` crate in
//! histogram mode (constant memory however long it runs).

/// Momentary (400 ms), short-term (3 s), integrated, loudness range and true peak.
pub struct Loudness {}

impl Loudness {
    pub fn new(sample_rate: u32) -> Self {
        let _ = sample_rate;
        unimplemented!("contract stub")
    }

    /// Planar stereo block of any length (`left.len() == right.len()`). Must not allocate.
    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        let _ = (left, right);
        unimplemented!("contract stub")
    }

    /// LUFS, `None` until the window is filled or while below the absolute gate (silence).
    pub fn momentary(&self) -> Option<f32> {
        unimplemented!("contract stub")
    }

    pub fn short_term(&self) -> Option<f32> {
        unimplemented!("contract stub")
    }

    /// Gated integrated loudness since the last `reset`, `None` before any gated block.
    pub fn integrated(&self) -> Option<f32> {
        unimplemented!("contract stub")
    }

    /// Loudness range in LU since the last `reset`.
    pub fn range(&self) -> Option<f32> {
        unimplemented!("contract stub")
    }

    /// Highest true peak of both channels since the last `reset`, dBTP (floored at
    /// `level::SILENCE_DB`).
    pub fn true_peak_max_db(&self) -> f32 {
        unimplemented!("contract stub")
    }

    /// Audio time covered since the last `reset`, in seconds.
    pub fn duration_s(&self) -> f64 {
        unimplemented!("contract stub")
    }

    /// Restarts integrated loudness, range, true peak and duration.
    pub fn reset(&mut self) {
        unimplemented!("contract stub")
    }
}
