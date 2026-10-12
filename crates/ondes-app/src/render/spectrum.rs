//! Spectrum curves (live, peak, reference) rendered with wgpu.

use eframe::{egui, egui_wgpu};

/// Curves in dB, each sampled at the same number of points spread evenly from the left to
/// the right edge of the rect (the caller already put them on a log-frequency axis).
pub struct Curves<'a> {
    /// Live signal: `SIGNAL` line with a soft glow and a gradient fill down to transparent.
    pub live: &'a [f32],
    /// Peak hold: thin `PEAK` line.
    pub peak: Option<&'a [f32]>,
    /// Frozen reference "B": dashed `TEXT_MUTED` line.
    pub reference: Option<&'a [f32]>,
    /// dB at the top and bottom edges of the rect (e.g. 0 and −96). Values outside are clamped.
    pub db_top: f32,
    pub db_bottom: f32,
}

/// Creates GPU resources once; call from `OndesApp::new` with `cc.wgpu_render_state`.
pub fn init(render_state: &egui_wgpu::RenderState) {
    let _ = render_state;
}

/// Adds a paint callback drawing `curves` inside `rect` (clipped to it). The background and
/// grid are painted by the caller before this call, labels after.
pub fn paint(painter: &egui::Painter, rect: egui::Rect, curves: &Curves<'_>) {
    let _ = (painter, rect, curves);
}
