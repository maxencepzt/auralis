//! Stereo screen: goniometer (Lissajous or polar) with persistence, correlation, balance,
//! per-band width and correlation, mono compatibility.

use eframe::egui::Ui;

use crate::engine::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GonioMode {
    /// Diamond with M, S, L, R axes.
    #[default]
    Lissajous,
    /// Half-disc: angle = stereo position, radius = level.
    Polar,
}

/// UI-side stereo state.
pub struct StereoView {
    pub mode: GonioMode,
    /// 0..0.98, as for the oscilloscope.
    pub persistence: f32,
    /// Manual zoom (×1..×16) when auto gain is off.
    pub zoom: f32,
    pub auto_gain: bool,
    pub mono_alert: bool,
}

impl Default for StereoView {
    fn default() -> Self {
        Self {
            mode: GonioMode::Lissajous,
            persistence: 0.8,
            zoom: 1.0,
            auto_gain: true,
            mono_alert: true,
        }
    }
}

/// Full Stereo screen filling the available space.
pub fn screen(ui: &mut Ui, snap: &Snapshot, view: &mut StereoView) {
    let _ = (ui, snap, view);
}

/// Overview column (~300 px wide): mini goniometer, correlation, balance.
pub fn compact(ui: &mut Ui, snap: &Snapshot, view: &mut StereoView) {
    let _ = (ui, snap, view);
}

pub fn settings_ui(ui: &mut Ui, view: &mut StereoView) {
    let _ = (ui, view);
}
