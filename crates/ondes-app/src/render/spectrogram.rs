//! Scrolling spectrogram: circular GPU texture fed column by column with `write_texture`,
//! scrolled by a UV offset in the shader, colored through a palette texture.

use eframe::{egui, egui_wgpu};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Palette {
    /// Glace
    #[default]
    Ice,
    Magma,
    /// Gris
    Gray,
}

impl Palette {
    /// The seven color stops from the design system, weakest to strongest.
    pub fn stops(self) -> [egui::Color32; 7] {
        unimplemented!("contract stub")
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Most recent columns shown across the rect (≤ capacity).
    pub visible_columns: u32,
    /// dB mapped to the first palette stop and to the last one.
    pub db_floor: f32,
    pub db_ceiling: f32,
    pub palette: Palette,
    /// false: time runs right to left, newest column at the right edge, low frequencies at
    /// the bottom. true: newest row at the top edge, time runs downward, low frequencies at
    /// the left.
    pub vertical: bool,
}

/// Creates the history texture (`rows` × `capacity` columns) and palette textures.
pub fn init(render_state: &egui_wgpu::RenderState, rows: u32, capacity: u32) {
    let _ = (render_state, rows, capacity);
}

/// Forgets all columns (scale or FFT change).
pub fn clear(render_state: &egui_wgpu::RenderState) {
    let _ = render_state;
}

/// Appends columns, oldest first; `columns.len()` is a multiple of `rows`, values in dB,
/// row 0 = lowest frequency. Only the new columns are uploaded.
pub fn upload(render_state: &egui_wgpu::RenderState, columns: &[f32]) {
    let _ = (render_state, columns);
}

/// Adds a paint callback drawing the latest `view.visible_columns` columns into `rect`,
/// plus a glowing playhead on the newest edge.
pub fn paint(painter: &egui::Painter, rect: egui::Rect, view: &View) {
    let _ = (painter, rect, view);
}
