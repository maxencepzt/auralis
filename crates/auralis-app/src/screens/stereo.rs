//! Stereo screen: goniometer (Lissajous or polar) with persistence, correlation, balance,
//! per-band width and correlation, mono compatibility.
//!
//! Goniometer convention (normalized so the diamond is full scale at zoom ×1):
//! x = (R − L) / 2 (Side, positive to the right), y = (L + R) / 2 (Mid, up). Mono is a
//! vertical line, L only leans to the upper-left diagonal, R only to the upper-right one,
//! out-of-phase content spreads horizontally.

use std::f32::consts::{FRAC_PI_4, PI};

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Mesh, Painter, Pos2, Rect, RichText, Sense,
    Shape, Stroke, Ui, UiBuilder, pos2, vec2,
};

use crate::engine::Snapshot;
use crate::render::scope::{self as renderer, Style, Trace};
use crate::theme::{
    self, ALERT, ANALYSIS_BG, BORDER, GRID, PEAK, SIGNAL, TEXT, TEXT_MUTED, TEXT_SECONDARY, fr,
};
use crate::widgets::segmented;

/// Persistence buffer keys of the full screen and of the overview goniometer.
const SCREEN_ID: u64 = 2;
const COMPACT_ID: u64 = 3;
const MAX_GAIN: f32 = 16.0;
/// Display smoothing of the meter values, s.
const SMOOTH_S: f32 = 0.12;
/// Mono message thresholds on the correlation, with hysteresis so it never flickers.
const MONO_OK: f32 = 0.3;
const HYSTERESIS: f32 = 0.05;
/// Below this RMS (about −80 dBFS) the stereo readings mean nothing.
const SILENCE_RMS: f32 = 1e-4;

const GAP: f32 = 12.0;
const MIN_SIZE: egui::Vec2 = vec2(640.0, 484.0);
const CORR_PANEL_H: f32 = 204.0;
const IMAGE_PANEL_H: f32 = 268.0;
const IMAGE_ONLY_H: f32 = 152.0;
const BANDS: [(&str, &str); 3] = [
    ("Graves", "< 200 Hz"),
    ("Médiums", "200 Hz – 4 kHz"),
    ("Aigus", "> 4 kHz"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GonioMode {
    /// Diamond with M, S, L, R axes.
    #[default]
    Lissajous,
    /// Half-disc: angle = stereo position, radius = level.
    Polar,
}

/// Mono compatibility, ordered from worst to best.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Mono {
    Problem,
    Watch,
    Ok,
}

impl Mono {
    fn of(correlation: f32) -> Self {
        if correlation >= MONO_OK {
            Mono::Ok
        } else if correlation >= 0.0 {
            Mono::Watch
        } else {
            Mono::Problem
        }
    }

    /// State change only once the correlation is `HYSTERESIS` past a threshold.
    fn next(self, correlation: f32) -> Self {
        let up = Mono::of(correlation - HYSTERESIS);
        let down = Mono::of(correlation + HYSTERESIS);
        if up > self {
            up
        } else if down < self {
            down
        } else {
            self
        }
    }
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
    auto: f32,
    correlation: f32,
    balance: f32,
    width: f32,
    band_correlation: [f32; 3],
    band_width: [f32; 3],
    mono: Mono,
    silent: bool,
    last_update: f64,
    points: Vec<[f32; 2]>,
}

impl Default for StereoView {
    fn default() -> Self {
        Self {
            mode: GonioMode::Lissajous,
            persistence: 0.8,
            zoom: 1.0,
            auto_gain: true,
            mono_alert: true,
            auto: 1.0,
            correlation: 0.0,
            balance: 0.0,
            width: 0.0,
            band_correlation: [0.0; 3],
            band_width: [0.0; 3],
            mono: Mono::Ok,
            silent: true,
            last_update: f64::NEG_INFINITY,
            points: Vec::with_capacity(crate::engine::GONIO_POINTS),
        }
    }
}

impl StereoView {
    /// Smooths the readings once per frame, whichever of `screen` and `compact` runs first.
    fn update(&mut self, ui: &Ui, snap: &Snapshot) -> f32 {
        let (now, dt) = ui.input(|i| (i.time, i.stable_dt.min(0.1)));
        if now == self.last_update {
            return dt;
        }
        self.last_update = now;

        // Auto gain: rise at once, relax over ~1 s, so the cloud fills about 90 % of the diamond.
        let peak = snap
            .gonio
            .iter()
            .fold(0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()));
        let target = if peak > 1e-4 {
            (0.9 / peak).clamp(1.0, MAX_GAIN)
        } else {
            1.0
        };
        self.auto = if target < self.auto {
            target
        } else {
            self.auto + (target - self.auto) * dt.min(1.0)
        };

        let k = 1.0 - (-dt / SMOOTH_S).exp();
        let smooth = |v: &mut f32, x: f32| *v += (x.clamp(-1.0, 1.0) - *v) * k;
        smooth(&mut self.correlation, snap.correlation);
        smooth(&mut self.balance, snap.balance);
        smooth(&mut self.width, snap.width);
        for b in 0..3 {
            smooth(&mut self.band_correlation[b], snap.band_correlation[b]);
            smooth(&mut self.band_width[b], snap.band_width[b]);
        }
        self.silent = snap.rms[0].max(snap.rms[1]) < SILENCE_RMS;
        self.mono = self.mono.next(self.correlation);
        dt
    }

    fn gain(&self) -> f32 {
        if self.auto_gain { self.auto } else { self.zoom }
    }

    /// Fills `points` with the cloud in the renderer's normalized coordinates.
    fn cloud(&mut self, snap: &Snapshot, mode: GonioMode) {
        let g = self.gain();
        self.points.clear();
        self.points.extend(snap.gonio.iter().map(|&[l, r]| {
            let (x, y) = ((r - l) * 0.5 * g, (l + r) * 0.5 * g);
            match mode {
                GonioMode::Lissajous => [x, y],
                // Point reflection keeps the stereo position: −L is still "left".
                GonioMode::Polar if y < 0.0 => [-x, -2.0 * y - 1.0],
                GonioMode::Polar => [x, 2.0 * y - 1.0],
            }
        }));
    }
}

/// Full Stereo screen filling the available space.
pub fn screen(ui: &mut Ui, snap: &Snapshot, view: &mut StereoView) {
    let dt = view.update(ui, snap);
    let size = ui.available_size().max(MIN_SIZE);
    let (full, _) = ui.allocate_exact_size(size, Sense::hover());

    let (gonio, corr, image) = if full.width() >= 700.0 {
        let split = full.right() - (full.width() * 0.36).clamp(290.0, 400.0);
        let corr_bottom = full.top() + CORR_PANEL_H;
        (
            Rect::from_min_max(full.min, pos2(split - GAP, full.bottom())),
            Rect::from_min_max(pos2(split, full.top()), pos2(full.right(), corr_bottom)),
            Rect::from_min_max(pos2(split, corr_bottom + GAP), full.max),
        )
    } else {
        let top = full.bottom() - IMAGE_PANEL_H;
        let mid = full.center().x;
        (
            Rect::from_min_max(full.min, pos2(full.right(), top - GAP)),
            Rect::from_min_max(pos2(full.left(), top), pos2(mid - GAP / 2.0, full.bottom())),
            Rect::from_min_max(pos2(mid + GAP / 2.0, top), full.max),
        )
    };

    let aside = if view.auto_gain {
        format!("gain auto ×{}", fr(f64::from(view.gain()), 1))
    } else {
        format!("zoom ×{}", fr(f64::from(view.gain()), 1))
    };
    let mode = view.mode;
    view.cloud(snap, mode);
    panel_at(ui, gonio, "Goniomètre", &aside, |p, r| {
        let plot = match mode {
            GonioMode::Lissajous => paint_diamond(p, r, 12.0),
            GonioMode::Polar => paint_half_disc(p, r),
        };
        paint_cloud(p, plot, SCREEN_ID, view, dt);
    });

    let pulse = ui.input(|i| i.time) as f32;
    let alert = ui.ctx().animate_bool_with_time(
        egui::Id::new("stereo_mono_alert"),
        view.mono == Mono::Problem && view.mono_alert && !view.silent,
        0.4,
    );
    panel_at(ui, corr, "Corrélation de phase", "−1 … +1", |p, r| {
        paint_correlation(p, r, view, alert, pulse);
    });
    // Tall enough: the band table gets its own panel, rows spread over the height.
    if image.height() >= IMAGE_PANEL_H + GAP + 180.0 {
        let split = image.top() + IMAGE_ONLY_H;
        let (image, bands) = (
            Rect::from_min_max(image.min, pos2(image.right(), split)),
            Rect::from_min_max(pos2(image.left(), split + GAP), image.max),
        );
        panel_at(ui, image, "Image stéréo", "", |p, r| {
            paint_image(p, r, view, false);
        });
        panel_at(ui, bands, "Par bande", "", |p, r| paint_bands(p, r, view));
    } else {
        panel_at(ui, image, "Image stéréo", "", |p, r| {
            paint_image(p, r, view, true);
        });
    }
}

/// Overview column (~300 px wide): mini goniometer, correlation, balance. Content only, the
/// caller wraps it in a panel.
pub fn compact(ui: &mut Ui, snap: &Snapshot, view: &mut StereoView) {
    let dt = view.update(ui, snap);
    let w = ui.available_width();
    let side = (w * 0.48).clamp(100.0, 150.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, side), Sense::hover());
    let p = ui.painter_at(rect);

    // The overview always shows the diamond: a half-disc would be too small here.
    view.cloud(snap, GonioMode::Lissajous);
    let gonio = Rect::from_min_size(rect.min, vec2(side, side));
    let plot = paint_diamond(&p, gonio, 9.0);
    paint_cloud(&p, plot, COMPACT_ID, view, dt);

    let x = gonio.right() + 14.0;
    let mut y = rect.top() + 4.0;
    p.text(
        pos2(x, y),
        Align2::LEFT_TOP,
        "Corrélation",
        FontId::proportional(11.0),
        TEXT_MUTED,
    );
    y += 16.0;
    p.text(
        pos2(x, y),
        Align2::LEFT_TOP,
        signed(view.correlation, 2),
        theme::mono(24.0),
        corr_color(view.correlation),
    );
    y += 34.0;
    p.text(
        pos2(x, y),
        Align2::LEFT_TOP,
        "Largeur",
        FontId::proportional(11.0),
        TEXT_MUTED,
    );
    p.text(
        pos2(rect.right(), y),
        Align2::RIGHT_TOP,
        percent(view.width),
        theme::mono(12.0),
        TEXT,
    );
    let (text, color) = mono_message(view, true);
    let dot = pos2(x + 4.0, rect.bottom() - 12.0);
    p.circle_filled(dot, 3.5, color);
    p.text(
        dot + vec2(9.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(12.0),
        color,
    );

    ui.add_space(6.0);
    let (bar, _) = ui.allocate_exact_size(vec2(w, 10.0), Sense::hover());
    paint_correlation_bar(&ui.painter_at(bar.expand(4.0)), bar, view.correlation);
    let (ticks, _) = ui.allocate_exact_size(vec2(w, 12.0), Sense::hover());
    paint_ticks(&ui.painter_at(ticks), ticks, &[-1.0, 0.0, 1.0]);

    ui.add_space(4.0);
    let (row, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
    paint_balance_row(&ui.painter_at(row.expand(4.0)), row, view.balance);
}

pub fn settings_ui(ui: &mut Ui, view: &mut StereoView) {
    label(ui, "Mode");
    segmented(
        ui,
        &mut view.mode,
        &[
            (GonioMode::Lissajous, "Lissajous"),
            (GonioMode::Polar, "Polaire"),
        ],
    );
    label(ui, "Persistance");
    ui.add(
        egui::Slider::new(&mut view.persistence, 0.0..=0.98)
            .custom_formatter(|v, _| format!("{} %", fr(v * 100.0, 0))),
    );
    label(ui, "Zoom");
    ui.add_enabled(
        !view.auto_gain,
        egui::Slider::new(&mut view.zoom, 1.0..=MAX_GAIN)
            .logarithmic(true)
            .custom_formatter(|v, _| format!("×{}", fr(v, 1))),
    );
    ui.add_space(6.0);
    ui.checkbox(&mut view.auto_gain, "Gain automatique");
    ui.checkbox(&mut view.mono_alert, "Alerte mono");
}

fn label(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).color(TEXT_MUTED));
}

/// Standard panel filling `rect`: title row (with a muted aside on the right), then a
/// painted body using the remaining space.
fn panel_at(ui: &mut Ui, rect: Rect, title: &str, aside: &str, body: impl FnOnce(&Painter, Rect)) {
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    theme::panel().show(&mut child, |ui| {
        ui.set_min_size(ui.available_size());
        ui.horizontal(|ui| {
            theme::panel_title(ui, title);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(aside)
                        .font(theme::mono(11.0))
                        .color(TEXT_MUTED),
                );
            });
        });
        ui.add_space(8.0);
        let (body_rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        body(&ui.painter_at(body_rect.expand(2.0)), body_rect);
    });
}

fn paint_cloud(p: &Painter, plot: Rect, id: u64, view: &StereoView, dt: f32) {
    let trace = Trace {
        points: &view.points,
        color: SIGNAL,
        style: Style::Dots,
    };
    renderer::paint(p, plot, id, &[trace], view.persistence, dt);
}

/// Diamond background, M/S/L/R axes and labels; returns the square the cloud is drawn in.
fn paint_diamond(p: &Painter, area: Rect, label_room: f32) -> Rect {
    let side = (area.width().min(area.height()) - 2.0 * label_room).max(10.0);
    let plot = Rect::from_center_size(area.center(), vec2(side, side));
    let c = plot.center();
    let h = side / 2.0;
    let at = |x: f32, y: f32| c + vec2(x * h, -y * h);
    let diamond = |s: f32| vec![at(0.0, s), at(s, 0.0), at(0.0, -s), at(-s, 0.0)];

    p.add(Shape::convex_polygon(
        diamond(1.0),
        ANALYSIS_BG,
        Stroke::NONE,
    ));
    p.add(Shape::closed_line(diamond(0.5), Stroke::new(1.0, GRID)));
    let strong = Stroke::new(1.0, GRID.gamma_multiply(1.8));
    p.line_segment([at(0.0, -1.0), at(0.0, 1.0)], strong);
    p.line_segment([at(-1.0, 0.0), at(1.0, 0.0)], strong);
    // L and R axes end at the middle of the L = ±1 and R = ±1 edges.
    for s in [-1.0, 1.0] {
        p.extend(Shape::dashed_line(
            &[at(-0.5 * s, -0.5), at(0.5 * s, 0.5)],
            Stroke::new(1.0, GRID.gamma_multiply(1.4)),
            4.0,
            4.0,
        ));
    }
    p.add(Shape::closed_line(
        diamond(1.0),
        Stroke::new(1.0, BORDER.gamma_multiply(1.6)),
    ));

    let font = theme::mono(if label_room > 10.0 { 11.0 } else { 9.0 });
    let off = label_room * 0.55;
    p.text(
        at(0.0, 1.0) - vec2(0.0, off),
        Align2::CENTER_CENTER,
        "M",
        font.clone(),
        TEXT_MUTED,
    );
    p.text(
        at(-1.0, 0.0) - vec2(off, 0.0),
        Align2::CENTER_CENTER,
        "+S",
        font.clone(),
        TEXT_MUTED,
    );
    p.text(
        at(1.0, 0.0) + vec2(off, 0.0),
        Align2::CENTER_CENTER,
        "−S",
        font.clone(),
        TEXT_MUTED,
    );
    let d = off * 0.9;
    p.text(
        at(-0.5, 0.5) + vec2(-d, -d),
        Align2::CENTER_CENTER,
        "L",
        font.clone(),
        SIGNAL,
    );
    p.text(
        at(0.5, 0.5) + vec2(d, -d),
        Align2::CENTER_CENTER,
        "R",
        font,
        PEAK,
    );
    plot
}

/// Half-disc background, level arcs and position spokes; returns the cloud rect (2:1).
fn paint_half_disc(p: &Painter, area: Rect) -> Rect {
    let r = ((area.width() - 48.0) / 2.0)
        .min(area.height() - 44.0)
        .max(10.0);
    let c = pos2(area.center().x, area.center().y + r / 2.0);
    let at = |radius: f32, angle: f32| c + radius * r * vec2(angle.cos(), -angle.sin());
    let arc =
        |radius: f32| -> Vec<Pos2> { (0..=96).map(|i| at(radius, PI * i as f32 / 96.0)).collect() };

    p.add(Shape::convex_polygon(arc(1.0), ANALYSIS_BG, Stroke::NONE));
    for radius in [0.25, 0.5, 0.75] {
        p.add(Shape::line(arc(radius), Stroke::new(1.0, GRID)));
    }
    let strong = Stroke::new(1.0, GRID.gamma_multiply(1.8));
    for k in 0..=4 {
        let a = FRAC_PI_4 * k as f32;
        let stroke = if k == 2 || k % 4 == 0 {
            strong
        } else {
            Stroke::new(1.0, GRID.gamma_multiply(1.4))
        };
        p.line_segment([c, at(1.0, a)], stroke);
    }
    p.add(Shape::line(
        arc(1.0),
        Stroke::new(1.0, BORDER.gamma_multiply(1.6)),
    ));

    let font = theme::mono(11.0);
    let label = |a: f32, text: &str, color: Color32| {
        p.text(
            at(1.0, a) + 14.0 * vec2(a.cos(), -a.sin()),
            Align2::CENTER_CENTER,
            text,
            font.clone(),
            color,
        );
    };
    label(0.5 * PI, "M", TEXT_MUTED);
    label(0.75 * PI, "L", SIGNAL);
    label(0.25 * PI, "R", PEAK);
    label(PI, "+S", TEXT_MUTED);
    label(0.0, "−S", TEXT_MUTED);
    for radius in [0.5, 1.0] {
        p.text(
            at(radius, 0.0) + vec2(0.0, 4.0),
            Align2::CENTER_TOP,
            fr(f64::from(radius), 1),
            theme::mono(9.0),
            TEXT_MUTED,
        );
    }
    Rect::from_min_max(pos2(c.x - r, c.y - r), pos2(c.x + r, c.y))
}

fn paint_correlation(p: &Painter, r: Rect, view: &StereoView, alert: f32, time: f32) {
    let value = if view.silent { 0.0 } else { view.correlation };
    p.text(
        r.left_top(),
        Align2::LEFT_TOP,
        if view.silent {
            "—".to_owned()
        } else {
            signed(value, 2)
        },
        theme::mono(30.0),
        if view.silent {
            TEXT_MUTED
        } else {
            corr_color(value)
        },
    );
    p.text(
        r.right_top() + vec2(0.0, 6.0),
        Align2::RIGHT_TOP,
        format!("largeur {}", percent(view.width)),
        theme::mono(12.0),
        TEXT_SECONDARY,
    );
    let bar = Rect::from_min_size(r.left_top() + vec2(0.0, 44.0), vec2(r.width(), 14.0));
    paint_correlation_bar(p, bar, value);
    let ticks = Rect::from_min_size(bar.left_bottom() + vec2(0.0, 6.0), vec2(r.width(), 12.0));
    paint_ticks(p, ticks, &[-1.0, -0.5, 0.0, 0.5, 1.0]);

    // Mono compatibility: a soft 0.5 Hz breathing on alert, never a hard blink.
    let (text, color) = mono_message(view, false);
    let galley = p.layout(
        text.to_owned(),
        FontId::proportional(12.5),
        color,
        r.width() - 46.0,
    );
    let box_h = (galley.size().y + 14.0).max(30.0);
    let top = (ticks.bottom() + 10.0).min(r.bottom() - box_h);
    let rect = Rect::from_min_size(pos2(r.left(), top), vec2(r.width(), box_h));
    let breathe = 0.5 - 0.5 * (time * PI).cos();
    let fill = 0.08 + alert * (0.08 + 0.08 * breathe);
    p.rect(
        rect,
        6,
        color.gamma_multiply(fill),
        Stroke::new(1.0, color.gamma_multiply(0.3 + 0.4 * alert)),
        egui::StrokeKind::Inside,
    );
    let icon = pos2(rect.left() + 18.0, rect.center().y);
    if alert > 0.01 {
        p.circle_filled(icon, 8.0, color.gamma_multiply(alert));
        p.text(
            icon,
            Align2::CENTER_CENTER,
            "!",
            FontId::new(12.0, theme::semibold()),
            ANALYSIS_BG,
        );
    }
    if alert < 0.99 {
        p.circle_filled(icon, 4.0, color.gamma_multiply(1.0 - alert));
    }
    p.galley(
        pos2(rect.left() + 34.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}

/// Balance and width, plus the band table when `bands` (single-panel layouts).
fn paint_image(p: &Painter, r: Rect, view: &StereoView, bands: bool) {
    let row = Rect::from_min_size(r.min, vec2(r.width(), 32.0));
    paint_balance_row(p, row, view.balance);

    let row = row.translate(vec2(0.0, 44.0));
    p.text(
        row.left_top(),
        Align2::LEFT_TOP,
        "Largeur",
        FontId::proportional(12.0),
        TEXT_SECONDARY,
    );
    p.text(
        row.right_top(),
        Align2::RIGHT_TOP,
        percent(view.width),
        theme::mono(12.0),
        TEXT,
    );
    let bar = Rect::from_min_max(pos2(row.left(), row.bottom() - 8.0), row.right_bottom());
    paint_width_bar(p, bar, view.width);

    if bands {
        let top = row.bottom() + 16.0;
        p.hline(r.x_range(), top, Stroke::new(1.0, BORDER));
        paint_bands(
            p,
            Rect::from_min_max(pos2(r.left(), top + 10.0), r.max),
            view,
        );
    }
}

/// Per band table: name, width bar, correlation bar, rows spread over `r`.
fn paint_bands(p: &Painter, r: Rect, view: &StereoView) {
    let name_w = (r.width() * 0.3).clamp(86.0, 110.0);
    let value_w = 44.0;
    let col_w = (r.width() - name_w) / 2.0;
    let col = |i: f32| name_w + col_w * i;
    let small = FontId::proportional(10.5);
    let header_y = r.top();
    p.text(
        pos2(r.left() + col(0.0), header_y),
        Align2::LEFT_TOP,
        "Largeur",
        small.clone(),
        TEXT_MUTED,
    );
    p.text(
        pos2(r.left() + col(1.0) + 8.0, header_y),
        Align2::LEFT_TOP,
        "Corrélation",
        small,
        TEXT_MUTED,
    );
    let row_h = ((r.bottom() - header_y - 18.0) / 3.0).clamp(26.0, 64.0);
    let bar_h = if row_h > 44.0 { 8.0 } else { 6.0 };
    for (b, (name, range)) in BANDS.iter().enumerate() {
        let y = header_y + 18.0 + row_h * b as f32;
        let mid = y + row_h / 2.0;
        // Short rows: the band name alone.
        let two_lines = row_h >= 32.0;
        p.text(
            pos2(r.left(), if two_lines { mid - 1.0 } else { mid }),
            if two_lines {
                Align2::LEFT_BOTTOM
            } else {
                Align2::LEFT_CENTER
            },
            *name,
            FontId::proportional(12.5),
            TEXT_SECONDARY,
        );
        if two_lines {
            p.text(
                pos2(r.left(), mid + 1.0),
                Align2::LEFT_TOP,
                *range,
                theme::mono(9.5),
                TEXT_MUTED,
            );
        }

        let x0 = r.left() + col(0.0);
        let w = col_w - value_w - 6.0;
        let bar = Rect::from_center_size(pos2(x0 + w / 2.0, mid), vec2(w, bar_h));
        paint_width_bar(p, bar, view.band_width[b]);
        p.text(
            pos2(x0 + col_w - 10.0, mid),
            Align2::RIGHT_CENTER,
            percent(view.band_width[b]),
            theme::mono(11.0),
            TEXT,
        );

        let x1 = r.left() + col(1.0) + 8.0;
        let w = col_w - value_w - 14.0;
        let c = view.band_correlation[b];
        let bar = Rect::from_center_size(pos2(x1 + w / 2.0, mid), vec2(w, bar_h));
        paint_correlation_bar(p, bar, c);
        p.text(
            pos2(r.right(), mid),
            Align2::RIGHT_CENTER,
            signed(c, 2),
            theme::mono(11.0),
            corr_color(c),
        );
    }
}

/// "Balance" label, value and a centred L … R bar along the bottom of `row`.
fn paint_balance_row(p: &Painter, row: Rect, balance: f32) {
    p.text(
        row.left_top(),
        Align2::LEFT_TOP,
        "Balance",
        FontId::proportional(12.0),
        TEXT_SECONDARY,
    );
    let text = if balance.abs() < 0.005 {
        "C".to_owned()
    } else {
        format!(
            "{} {} %",
            if balance < 0.0 { "L" } else { "R" },
            fr(f64::from(balance.abs() * 100.0), 0)
        )
    };
    p.text(
        row.right_top(),
        Align2::RIGHT_TOP,
        text,
        theme::mono(12.0),
        TEXT,
    );
    let y = row.bottom() - 4.0;
    let bar = Rect::from_min_max(
        pos2(row.left() + 14.0, y - 4.0),
        pos2(row.right() - 14.0, y + 4.0),
    );
    p.text(
        pos2(row.left(), y),
        Align2::LEFT_CENTER,
        "L",
        theme::mono(10.0),
        SIGNAL,
    );
    p.text(
        pos2(row.right(), y),
        Align2::RIGHT_CENTER,
        "R",
        theme::mono(10.0),
        PEAK,
    );
    p.rect_filled(bar, 3, ANALYSIS_BG);
    let x = bar.center().x + bar.width() / 2.0 * balance.clamp(-1.0, 1.0);
    let fill = Rect::from_x_y_ranges(x.min(bar.center().x)..=x.max(bar.center().x), bar.y_range());
    p.rect_filled(fill, 0, SIGNAL.gamma_multiply(0.7));
    p.vline(
        bar.center().x,
        bar.y_range().expand(3.0),
        Stroke::new(1.0, TEXT_MUTED),
    );
    marker(p, bar, x);
}

fn paint_width_bar(p: &Painter, bar: Rect, width: f32) {
    p.rect_filled(bar, 3, ANALYSIS_BG);
    let x = bar.left() + bar.width() * width.clamp(0.0, 1.0);
    let mut mesh = Mesh::default();
    gradient(
        &mut mesh,
        Rect::from_x_y_ranges(bar.left()..=x, bar.y_range()),
        theme::METER_LOW,
        SIGNAL,
    );
    p.add(mesh);
    // 50 %: as much side as mid (uncorrelated).
    p.vline(
        bar.center().x,
        bar.y_range(),
        Stroke::new(1.0, TEXT_MUTED.gamma_multiply(0.6)),
    );
}

/// −1..+1 track with the red → amber → cyan gradient, bright from 0 to the value.
fn paint_correlation_bar(p: &Painter, bar: Rect, value: f32) {
    p.rect_filled(bar, 3, ANALYSIS_BG);
    let x = |v: f32| bar.center().x + bar.width() / 2.0 * v.clamp(-1.0, 1.0);
    let mut mesh = Mesh::default();
    let left = Rect::from_x_y_ranges(bar.left()..=bar.center().x, bar.y_range());
    let right = Rect::from_x_y_ranges(bar.center().x..=bar.right(), bar.y_range());
    gradient(&mut mesh, left, ALERT, PEAK);
    gradient(&mut mesh, right, PEAK, SIGNAL);
    let mut dim = mesh.clone();
    for v in &mut dim.vertices {
        v.color = v.color.gamma_multiply(0.22);
    }
    p.add(dim);
    let (a, b) = (x(0.0).min(x(value)), x(0.0).max(x(value)));
    p.with_clip_rect(Rect::from_x_y_ranges(a..=b, bar.y_range()))
        .add(mesh);
    p.vline(
        bar.center().x,
        bar.y_range().expand(3.0),
        Stroke::new(1.0, TEXT_MUTED),
    );
    marker(p, bar, x(value));
}

fn marker(p: &Painter, bar: Rect, x: f32) {
    let r = bar.y_range().expand(3.0);
    p.vline(x, r, Stroke::new(4.0, ANALYSIS_BG.gamma_multiply(0.8)));
    p.vline(x, r, Stroke::new(2.0, TEXT));
}

fn gradient(mesh: &mut Mesh, r: Rect, from: Color32, to: Color32) {
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(r.left_top(), from);
    mesh.colored_vertex(r.right_top(), to);
    mesh.colored_vertex(r.right_bottom(), to);
    mesh.colored_vertex(r.left_bottom(), from);
    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
}

fn paint_ticks(p: &Painter, r: Rect, ticks: &[f32]) {
    for &t in ticks {
        let x = r.center().x + r.width() / 2.0 * t;
        let align = if t <= -1.0 {
            Align2::LEFT_TOP
        } else if t >= 1.0 {
            Align2::RIGHT_TOP
        } else {
            Align2::CENTER_TOP
        };
        let text = if t == 0.0 {
            "0".to_owned()
        } else {
            signed(t, if t.fract() == 0.0 { 0 } else { 1 })
        };
        p.text(pos2(x, r.top()), align, text, theme::mono(10.0), TEXT_MUTED);
    }
}

/// Correlation color on the red (−1) → amber (0) → cyan (+1) gradient.
fn corr_color(c: f32) -> Color32 {
    let c = c.clamp(-1.0, 1.0);
    if c < 0.0 {
        PEAK.lerp_to_gamma(ALERT, -c)
    } else {
        PEAK.lerp_to_gamma(SIGNAL, c)
    }
}

fn mono_message(view: &StereoView, short: bool) -> (&'static str, Color32) {
    if view.silent {
        return ("Pas de signal", TEXT_MUTED);
    }
    match view.mono {
        Mono::Ok => ("Compatible mono", SIGNAL),
        Mono::Watch => ("À surveiller", PEAK),
        Mono::Problem if short => ("Problème de phase", ALERT),
        Mono::Problem => ("Problème de phase : risque d'annulation en mono", ALERT),
    }
}

fn signed(v: f32, decimals: usize) -> String {
    let s = fr(f64::from(v), decimals);
    if s.starts_with('\u{2212}') {
        s
    } else {
        format!("+{s}")
    }
}

fn percent(v: f32) -> String {
    format!("{} %", fr(f64::from(v.clamp(0.0, 1.0) * 100.0), 0))
}

#[cfg(test)]
mod tests {
    use super::Mono;

    #[test]
    fn mono_message_has_hysteresis() {
        let mut m = Mono::Ok;
        for (c, expected) in [
            (0.29, Mono::Ok),
            (0.24, Mono::Watch),
            (0.33, Mono::Watch),
            (-0.01, Mono::Watch),
            (-0.06, Mono::Problem),
            (0.02, Mono::Problem),
            (0.06, Mono::Watch),
            (0.36, Mono::Ok),
            (-0.5, Mono::Problem),
        ] {
            m = m.next(c);
            assert_eq!(m, expected, "correlation {c}");
        }
    }
}
