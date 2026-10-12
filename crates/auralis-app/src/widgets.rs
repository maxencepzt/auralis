//! Reusable controls.

use eframe::egui::{self, RichText, Stroke, Ui, vec2};

use crate::theme::{ANALYSIS_BG, BORDER};

/// Row of mutually exclusive buttons. Returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(ANALYSIS_BG)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(6)
        .inner_margin(2)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.spacing_mut().button_padding = vec2(8.0, 2.0);
            ui.horizontal(|ui| {
                for &(option, label) in options {
                    let selected = *value == option;
                    let text = RichText::new(label).size(12.0);
                    if ui.selectable_label(selected, text).clicked() && !selected {
                        *value = option;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Bottom of the level meter scales, dBFS.
pub const METER_MIN_DB: f32 = -60.0;
