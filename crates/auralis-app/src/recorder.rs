//! Retroactive recorder: the analysis thread keeps the last 30 s of stereo audio; on request
//! a copy is written to a WAV file on a background thread.

use std::path::PathBuf;
use std::sync::mpsc;

pub const RECORD_SECONDS: f32 = 30.0;

/// Path of the written file, or a French error message for the UI.
pub type SaveResult = Result<PathBuf, String>;

/// Ring of the last [`RECORD_SECONDS`] of stereo audio. `push` never allocates.
pub struct Recorder {}

impl Recorder {
    pub fn new(sample_rate: u32) -> Self {
        let _ = sample_rate;
        unimplemented!("contract stub")
    }

    /// Planar stereo block of any length.
    pub fn push(&mut self, left: &[f32], right: &[f32]) {
        let _ = (left, right);
        unimplemented!("contract stub")
    }

    /// Copies what is buffered (oldest first; less than 30 s right after start) and writes it
    /// to a new timestamped 32-bit float WAV in [`output_dir`] on a background thread; the
    /// result is sent on `done`. Allocates (it is called on a user click, not per block).
    pub fn save(&self, done: mpsc::Sender<SaveResult>) {
        let _ = done;
        unimplemented!("contract stub")
    }
}

/// The user's Music folder + "Auralis" (created if needed), or the OS config dir as fallback.
pub fn output_dir() -> PathBuf {
    unimplemented!("contract stub")
}
