//! Design system: colors, fonts and egui styling.

use std::sync::Arc;

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame,
    Layout, Margin, Painter, Rect, RichText, Sense, Stroke, TextStyle, Ui, UiBuilder,
    text::LayoutJob,
};

pub const APP_BG: Color32 = Color32::from_rgb(0x0B, 0x0D, 0x11);
pub const TOPBAR_BG: Color32 = Color32::from_rgb(0x0F, 0x12, 0x17);
pub const PANEL_BG: Color32 = Color32::from_rgb(0x12, 0x16, 0x1C);
pub const BORDER: Color32 = Color32::from_rgb(0x22, 0x28, 0x32);
pub const ANALYSIS_BG: Color32 = Color32::from_rgb(0x0E, 0x11, 0x16);
pub const GRID: Color32 = Color32::from_rgb(0x1A, 0x20, 0x28);

pub const TEXT: Color32 = Color32::from_rgb(0xE6, 0xE9, 0xEE);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xC9, 0xD1, 0xDB);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x8A, 0x93, 0xA3);

pub const SIGNAL: Color32 = Color32::from_rgb(0x4F, 0xD1, 0xE8);
pub const PEAK: Color32 = Color32::from_rgb(0xF2, 0xA9, 0x3B);
pub const ALERT: Color32 = Color32::from_rgb(0xF0, 0x60, 0x5D);

pub const METER_LOW: Color32 = Color32::from_rgb(0x1F, 0x5B, 0x8F);

pub const PANEL_RADIUS: u8 = 10;

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in [
        (
            "plex-sans",
            &include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf")[..],
        ),
        (
            "plex-sans-semibold",
            include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
        ),
        (
            "plex-mono",
            include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf"),
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(bytes)));
    }
    // Keep egui's bundled fonts as fallback for symbols Plex lacks.
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let with_fallback = |first: &str| {
        let mut v = vec![first.to_owned()];
        v.extend(fallback.iter().cloned());
        v
    };
    fonts
        .families
        .insert(FontFamily::Proportional, with_fallback("plex-sans"));
    fonts
        .families
        .insert(FontFamily::Monospace, with_fallback("plex-mono"));
    fonts
        .families
        .insert(semibold(), with_fallback("plex-sans-semibold"));
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, FontId::new(18.0, semibold())),
            (TextStyle::Monospace, mono(12.0)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 4.0);
        style.spacing.interact_size.y = 26.0;

        let v = &mut style.visuals;
        v.panel_fill = APP_BG;
        v.window_fill = PANEL_BG;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(PANEL_RADIUS);
        v.extreme_bg_color = ANALYSIS_BG;
        v.faint_bg_color = PANEL_BG;
        v.selection.bg_fill = SIGNAL.gamma_multiply(0.22);
        v.selection.stroke = Stroke::new(1.0, SIGNAL);
        v.hyperlink_color = SIGNAL;
        v.warn_fg_color = PEAK;
        v.error_fg_color = ALERT;

        let w = &mut v.widgets;
        w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_SECONDARY);
        for (state, fill) in [
            (&mut w.inactive, Color32::from_rgb(0x17, 0x1C, 0x23)),
            (&mut w.hovered, Color32::from_rgb(0x1D, 0x23, 0x2C)),
            (&mut w.active, Color32::from_rgb(0x22, 0x29, 0x33)),
            (&mut w.open, Color32::from_rgb(0x1D, 0x23, 0x2C)),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, BORDER);
            state.corner_radius = CornerRadius::same(6);
        }
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT_SECONDARY);
        w.hovered.fg_stroke = Stroke::new(1.0, TEXT);
        w.active.fg_stroke = Stroke::new(1.0, TEXT);
        w.open.fg_stroke = Stroke::new(1.0, TEXT);
    });
}

/// Rounded panel with the standard border.
pub fn panel() -> Frame {
    Frame::new()
        .fill(PANEL_BG)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(PANEL_RADIUS)
        .inner_margin(Margin::same(14))
}

/// Uppercase, letter-spaced 12 px semibold panel title.
pub fn panel_title(ui: &mut egui::Ui, title: &str) {
    let mut job = LayoutJob::default();
    job.append(
        &title.to_uppercase(),
        0.0,
        egui::TextFormat {
            font_id: FontId::new(12.0, semibold()),
            color: TEXT_MUTED,
            extra_letter_spacing: 1.4,
            ..Default::default()
        },
    );
    ui.label(job);
}

/// French number formatting: decimal comma and typographic minus.
pub fn fr(value: f64, decimals: usize) -> String {
    format!("{value:.decimals$}")
        .replace('.', ",")
        .replace('-', "\u{2212}")
}

/// Standard panel filling `rect`: title row (with a muted aside on the right), then a
/// painted body using the remaining space.
/// Panel with title and right-aligned aside text filling `rect`; `body` paints the content.
pub fn panel_at(
    ui: &mut Ui,
    rect: Rect,
    title: &str,
    aside: &str,
    body: impl FnOnce(&Painter, Rect),
) {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    panel().show(&mut child, |ui| {
        ui.set_min_size(ui.available_size());
        ui.horizontal(|ui| {
            panel_title(ui, title);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(aside).font(mono(11.0)).color(TEXT_MUTED));
            });
        });
        ui.add_space(4.0);
        let (r, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        body(&ui.painter_at(r.expand(4.0)), r);
    });
}

/// Linear blend in gamma space, `t` clamped to 0..1.
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn french_numbers() {
        assert_eq!(super::fr(-5.25, 1), "\u{2212}5,2");
        assert_eq!(super::fr(48.0, 0), "48");
    }
}
