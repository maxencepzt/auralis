//! Tuner screen: arc gauge, big note, readouts, harmonics H1-H16, 10 s pitch history.

use auralis_dsp::notes::Notation;
use eframe::egui::Ui;

use crate::engine::{PitchSettings, Snapshot};

/// UI-side tuner state: reference pitch, smoothed needle, history.
pub struct TunerView {
    /// La4 reference, 415..466 Hz.
    pub a4_hz: f32,
}

impl Default for TunerView {
    fn default() -> Self {
        Self { a4_hz: 440.0 }
    }
}

impl TunerView {
    /// Call every frame (even when the tuner is hidden) so the history keeps running.
    /// `now_s` is egui's input time.
    pub fn update(&mut self, snap: &Snapshot, now_s: f64) {
        let _ = (snap, now_s);
    }
}

/// Full tuner screen filling the available space.
pub fn screen(ui: &mut Ui, snap: &Snapshot, view: &TunerView, notation: Notation) {
    let _ = (ui, snap, view, notation);
}

/// Compact readout for the overview column: note, Hz, cents.
pub fn compact(ui: &mut Ui, snap: &Snapshot, view: &TunerView, notation: Notation) {
    let _ = (ui, snap, view, notation);
}

/// Settings panel. Returns true when `pitch` (engine side) changed.
pub fn settings_ui(
    ui: &mut Ui,
    view: &mut TunerView,
    pitch: &mut PitchSettings,
    notation: &mut Notation,
) -> bool {
    let _ = (ui, view, pitch, notation);
    false
}
