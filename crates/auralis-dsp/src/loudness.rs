//! EBU R128 / ITU-R BS.1770 loudness of a stereo signal, through the `ebur128` crate in
//! histogram mode (constant memory however long it runs).

use crate::level::to_db;
use ebur128::{Channel, EbuR128, Mode};

/// Absolute gate of BS.1770: anything quieter reads as no loudness.
const ABSOLUTE_GATE_LUFS: f64 = -70.0;

/// Momentary (400 ms), short-term (3 s), integrated, loudness range and true peak.
pub struct Loudness {
    /// Momentary and short-term windows; never reset so they stay valid across `reset`.
    live: EbuR128,
    /// Integrated, range and true peak since the last `reset`.
    program: EbuR128,
    sample_rate: u32,
    live_frames: u64,
    program_frames: u64,
}

impl Loudness {
    pub fn new(sample_rate: u32) -> Self {
        let meter = |mode| {
            let mut m = EbuR128::new(2, sample_rate, mode | Mode::HISTOGRAM)
                .expect("sample rate supported by ebur128");
            m.set_channel_map(&[Channel::Left, Channel::Right])
                .expect("stereo channel map");
            m
        };
        Self {
            live: meter(Mode::M | Mode::S),
            program: meter(Mode::I | Mode::LRA | Mode::TRUE_PEAK),
            sample_rate,
            live_frames: 0,
            program_frames: 0,
        }
    }

    /// Planar stereo block of any length (`left.len() == right.len()`). Must not allocate.
    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        debug_assert_eq!(left.len(), right.len());
        // ebur128 only fails on mismatched channel lengths: drop such a block, never panic.
        let block = [left, right];
        if self.live.add_frames_planar_f32(&block).is_ok()
            && self.program.add_frames_planar_f32(&block).is_ok()
        {
            self.live_frames += left.len() as u64;
            self.program_frames += left.len() as u64;
        }
    }

    /// LUFS, `None` until the window is filled or while below the absolute gate (silence).
    pub fn momentary(&self) -> Option<f32> {
        self.live_window(400, self.live.loudness_momentary())
    }

    pub fn short_term(&self) -> Option<f32> {
        self.live_window(3000, self.live.loudness_shortterm())
    }

    /// Gated integrated loudness since the last `reset`, `None` before any gated block.
    pub fn integrated(&self) -> Option<f32> {
        let lufs = self.program.loudness_global().ok()?;
        lufs.is_finite().then_some(lufs as f32)
    }

    /// Loudness range in LU since the last `reset`.
    pub fn range(&self) -> Option<f32> {
        // No short-term block before 3 s, and ebur128 reports 0 LU then.
        if self.duration_s() < 3.0 || self.integrated().is_none() {
            return None;
        }
        let lu = self.program.loudness_range().ok()?;
        lu.is_finite().then_some(lu as f32)
    }

    /// Highest true peak of both channels since the last `reset`, dBTP (floored at
    /// `level::SILENCE_DB`).
    pub fn true_peak_max_db(&self) -> f32 {
        let peak = (0..2)
            .filter_map(|c| self.program.true_peak(c).ok())
            .fold(0.0, f64::max);
        to_db(peak as f32)
    }

    /// Audio time covered since the last `reset`, in seconds.
    pub fn duration_s(&self) -> f64 {
        self.program_frames as f64 / f64::from(self.sample_rate)
    }

    /// Restarts integrated loudness, range, true peak and duration.
    pub fn reset(&mut self) {
        self.program.reset();
        self.program_frames = 0;
    }

    fn live_window(&self, window_ms: u64, lufs: Result<f64, ebur128::Error>) -> Option<f32> {
        let filled = self.live_frames * 1000 >= window_ms * u64::from(self.sample_rate);
        let lufs = lufs.ok()?;
        (filled && lufs > ABSOLUTE_GATE_LUFS).then_some(lufs as f32)
    }
}
