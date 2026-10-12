//! Levels & LUFS screen: L, R, Mid, Side bars, loudness values, 60 s history, settings.

use eframe::egui::Ui;

use crate::engine::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Target {
    /// −14 LUFS
    #[default]
    Streaming,
    /// −9 LUFS
    Club,
    /// −23 LUFS (EBU R128)
    Broadcast,
    None,
}

impl Target {
    pub fn lufs(self) -> Option<f32> {
        match self {
            Target::Streaming => Some(-14.0),
            Target::Club => Some(-9.0),
            Target::Broadcast => Some(-23.0),
            Target::None => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scale {
    #[default]
    Dbfs,
    /// K-14: 0 on the scale at −14 dBFS RMS.
    K14,
    /// K-20: 0 on the scale at −20 dBFS RMS.
    K20,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Hold {
    OneSecond,
    #[default]
    ThreeSeconds,
    Infinite,
}

/// UI-side levels state: settings, meter ballistics and held peaks.
#[derive(Default)]
pub struct LevelsView {
    pub target: Target,
    pub scale: Scale,
    pub hold: Hold,
}

impl LevelsView {
    /// Call every frame, even when the screen is hidden (ballistics, held peaks).
    pub fn update(&mut self, snap: &Snapshot, dt_s: f32) {
        let _ = (snap, dt_s);
    }
}

/// Full Levels & LUFS screen filling the available space.
pub fn screen(ui: &mut Ui, snap: &Snapshot, view: &LevelsView) {
    let _ = (ui, snap, view);
}

/// Overview column (~300 px wide): L/R bars plus momentary, short-term, integrated and
/// true peak values.
pub fn compact(ui: &mut Ui, snap: &Snapshot, view: &LevelsView) {
    let _ = (ui, snap, view);
}

/// Settings panel. Returns true when the user asked to reset the integrated measurement.
pub fn settings_ui(ui: &mut Ui, view: &mut LevelsView) -> bool {
    let _ = (ui, view);
    false
}
