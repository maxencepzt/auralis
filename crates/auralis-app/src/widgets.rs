//! Reusable controls: segmented selector and level meters.

use eframe::egui::{
    self, Color32, CornerRadius, Mesh, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};

use crate::theme::{self, ALERT, ANALYSIS_BG, BORDER, GRID, METER_LOW, PEAK, SIGNAL, TEXT_MUTED};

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

pub const METER_MIN_DB: f32 = -60.0;
const ZONE_AMBER_DB: f32 = -18.0;
const ZONE_RED_DB: f32 = -6.0;
const SCALE_TICKS: [f32; 8] = [0.0, -6.0, -12.0, -18.0, -24.0, -36.0, -48.0, -60.0];

fn db_to_y(rect: Rect, db: f32) -> f32 {
    let t = ((db - METER_MIN_DB) / -METER_MIN_DB).clamp(0.0, 1.0);
    rect.bottom() - t * rect.height()
}

fn zone_color(db: f32) -> Color32 {
    if db > ZONE_RED_DB {
        ALERT
    } else if db > ZONE_AMBER_DB {
        PEAK
    } else {
        SIGNAL
    }
}

/// Vertical bar: RMS as gradient fill, peak as a thin line.
pub fn meter(ui: &mut Ui, size: egui::Vec2, rms_db: f32, peak_db: f32) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(3), ANALYSIS_BG);

    // Gradient segments (bottom dB, top dB, bottom color, top color), clipped at the RMS level.
    let segments = [
        (METER_MIN_DB, ZONE_AMBER_DB, METER_LOW, SIGNAL),
        (ZONE_AMBER_DB, ZONE_RED_DB, PEAK, PEAK),
        (ZONE_RED_DB, 0.0, ALERT, ALERT),
    ];
    let mut mesh = Mesh::default();
    for (lo, hi, c_lo, c_hi) in segments {
        let top = hi.min(rms_db);
        if top <= lo {
            break;
        }
        let t = (top - lo) / (hi - lo);
        let c_top = lerp_color(c_lo, c_hi, t);
        let (y0, y1) = (db_to_y(rect, lo), db_to_y(rect, top));
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(pos2(rect.left(), y0), c_lo);
        mesh.colored_vertex(pos2(rect.right(), y0), c_lo);
        mesh.colored_vertex(pos2(rect.right(), y1), c_top);
        mesh.colored_vertex(pos2(rect.left(), y1), c_top);
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    }
    painter.add(mesh);

    // Zone boundaries stay visible over the fill.
    for db in [ZONE_AMBER_DB, ZONE_RED_DB] {
        let y = db_to_y(rect, db);
        painter.hline(rect.x_range(), y, Stroke::new(1.0, GRID));
    }

    if peak_db > METER_MIN_DB {
        let y = db_to_y(rect, peak_db);
        painter.hline(rect.x_range(), y, Stroke::new(2.0, zone_color(peak_db)));
    }
}

/// dBFS labels aligned with [`meter`] bars of the same height.
pub fn meter_scale(ui: &mut Ui, size: egui::Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect.expand(8.0));
    for db in SCALE_TICKS {
        let y = db_to_y(rect, db);
        painter.text(
            Pos2::new(rect.right(), y),
            egui::Align2::RIGHT_CENTER,
            theme::fr(f64::from(db), 0),
            theme::mono(10.0),
            TEXT_MUTED,
        );
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}
