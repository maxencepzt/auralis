//! Phosphor-style traces (oscilloscope, X-Y, goniometer) rendered with wgpu: each scope keeps
//! an offscreen accumulation texture that fades over time, new traces are added with a glow,
//! and the result is composited over what egui painted below.

use eframe::{egui, egui_wgpu};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Connected polyline (oscilloscope, X-Y).
    Line,
    /// Separate dots (goniometer cloud).
    Dots,
}

/// Points in normalized coordinates: x and y in −1..1 across the rect, y up. Values outside
/// are clipped by the rect.
pub struct Trace<'a> {
    pub points: &'a [[f32; 2]],
    pub color: egui::Color32,
    pub style: Style,
}

/// Creates GPU resources once; call from `AuralisApp::new` with `cc.wgpu_render_state`.
pub fn init(render_state: &egui_wgpu::RenderState) {
    let _ = render_state;
}

/// Draws `traces` into the persistence buffer keyed by `id` (one per on-screen scope; it is
/// recreated when the rect size changes) and composites it into `rect`.
/// `persistence`: 0 = no trail, towards 1 = long phosphor trail; it is the fraction of the
/// previous image kept after 1/60 s, applied frame-rate independently using `dt_s`.
pub fn paint(
    painter: &egui::Painter,
    rect: egui::Rect,
    id: u64,
    traces: &[Trace<'_>],
    persistence: f32,
    dt_s: f32,
) {
    let _ = (painter, rect, id, traces, persistence, dt_s);
}
