//! Tuner screen: arc gauge, big note, readouts, harmonics H1-H16, 10 s pitch history.

use std::collections::VecDeque;
use std::f32::consts::PI;

use auralis_dsp::notes::{self, Notation, NoteInfo};
use auralis_dsp::pitch::Algorithm;
use auralis_dsp::spectrum::FLOOR_DB;
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Mesh, Painter, Pos2, Rect, RichText, Sense,
    Shape, Stroke, Ui, UiBuilder, epaint::PathShape, pos2, text::LayoutJob, vec2,
};

use crate::engine::{ChannelMode, HARMONICS, PitchRange, PitchSettings, Snapshot};
use crate::theme::{
    self, ALERT, ANALYSIS_BG, BORDER, GRID, METER_LOW, PANEL_BG, PEAK, SIGNAL, TEXT, TEXT_MUTED,
    TEXT_SECONDARY, fr,
};
use crate::widgets::segmented;

/// Below this clarity the reading is treated as "no pitch" (noise, chords, decay).
const MIN_CLARITY: f32 = 0.75;
/// Time constant of each of the two cascaded smoothing stages (~80 ms overall, no overshoot).
const SMOOTH_S: f32 = 0.04;
/// The last reading stays on screen this long after the pitch is lost.
const HOLD_S: f64 = 0.25;
const IN_TUNE_CENTS: f32 = 5.0;
const ALERT_CENTS: f32 = 25.0;
const HISTORY_S: f64 = 10.0;
const HISTORY_RANGE: f32 = 25.0;
const HARMONIC_FLOOR_DB: f32 = -60.0;
const HARMONIC_RELEASE_DB_PER_S: f32 = 40.0;
/// Half the gauge sweep, from the vertical to ±50 cents.
const SWEEP: f32 = 62.0 * PI / 180.0;
const MIN_SIZE: egui::Vec2 = vec2(700.0, 450.0);
const GAP: f32 = 12.0;

/// UI-side tuner state: reference pitch, smoothed needle, history.
pub struct TunerView {
    /// La4 reference, 415..466 Hz.
    pub a4_hz: f32,
    now_s: f64,
    last_valid_s: f64,
    /// Smoothed log2 of the measured frequency.
    log2_hz: Option<f32>,
    /// Second smoothing stage, drifts back to 0 without pitch.
    needle_cents: f32,
    /// 0 (idle) to 1 (pitch present): needle color and opacity.
    presence: f32,
    /// Harmonic levels relative to H1, smoothed (fast rise, slow fall).
    harmonics: [f32; HARMONICS],
    /// (time, deviation in cents) samples, `None` = no pitch.
    history: VecDeque<(f64, Option<f32>)>,
}

impl Default for TunerView {
    fn default() -> Self {
        Self {
            a4_hz: 440.0,
            now_s: 0.0,
            last_valid_s: f64::NEG_INFINITY,
            log2_hz: None,
            needle_cents: 0.0,
            presence: 0.0,
            harmonics: [HARMONIC_FLOOR_DB; HARMONICS],
            history: VecDeque::new(),
        }
    }
}

impl TunerView {
    /// Call every frame (even when the tuner is hidden) so the history keeps running.
    /// `now_s` is egui's input time.
    pub fn update(&mut self, snap: &Snapshot, now_s: f64) {
        let dt = (now_s - self.now_s).clamp(0.0, 0.1) as f32;
        self.now_s = now_s;
        let k = 1.0 - (-dt / SMOOTH_S).exp();

        let pitch = snap
            .pitch
            .filter(|p| p.clarity >= MIN_CLARITY && p.freq_hz > 0.0);
        if let Some(p) = pitch {
            let target = p.freq_hz.log2();
            self.log2_hz = Some(match self.log2_hz {
                // Glide within a quarter tone; jump to a new note at once.
                Some(l) if self.held() && (target - l).abs() < 1.0 / 24.0 => l + (target - l) * k,
                _ => target,
            });
            self.last_valid_s = now_s;
        }

        let reading = self.reading();
        let target = reading.map_or(0.0, |(_, n)| n.cents);
        self.needle_cents += (target - self.needle_cents) * k;
        let (aim, tau) = if reading.is_some() {
            (1.0, 0.06)
        } else {
            (0.0, 0.3)
        };
        self.presence += (aim - self.presence) * (1.0 - (-dt / tau).exp());

        let h1 = snap.harmonics_db[0];
        let valid = pitch.is_some() && h1 > FLOOR_DB + 1.0;
        for (shown, &db) in self.harmonics.iter_mut().zip(&snap.harmonics_db) {
            let target = if valid {
                (db - h1).clamp(HARMONIC_FLOOR_DB, 0.0)
            } else {
                HARMONIC_FLOOR_DB
            };
            *shown = if target > *shown {
                *shown + (target - *shown) * k
            } else {
                (*shown - HARMONIC_RELEASE_DB_PER_S * dt).max(target)
            };
        }

        let cents = pitch.and(reading).map(|(_, n)| n.cents);
        self.history.push_back((now_s, cents));
        while self
            .history
            .front()
            .is_some_and(|&(t, _)| now_s - t > HISTORY_S)
        {
            self.history.pop_front();
        }
    }

    fn held(&self) -> bool {
        self.now_s - self.last_valid_s < HOLD_S
    }

    /// Smoothed frequency and its nearest note, while a pitch is present (or just lost).
    fn reading(&self) -> Option<(f32, NoteInfo)> {
        let f = self.log2_hz.filter(|_| self.held())?.exp2();
        Some((f, notes::nearest_note(f, self.a4_hz)))
    }
}

fn state_color(cents: f32) -> Color32 {
    match cents.abs() {
        c if c <= IN_TUNE_CENTS => SIGNAL,
        c if c <= ALERT_CENTS => PEAK,
        _ => ALERT,
    }
}

fn hz_text(f: f32) -> String {
    format!("{} Hz", fr(f64::from(f), if f < 1000.0 { 2 } else { 1 }))
}

fn cents_text(cents: f32) -> String {
    let sign = if cents >= 0.05 { "+" } else { "" };
    format!("{sign}{} cents", fr(f64::from(cents), 1))
}

fn signed_label(v: i32) -> String {
    if v > 0 {
        format!("+{v}")
    } else {
        fr(f64::from(v), 0)
    }
}

/// Big note: pitch class plus smaller octave number.
fn note_job(n: Option<&NoteInfo>, notation: Notation, size: f32, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let format = |s: f32| egui::TextFormat {
        font_id: FontId::new(s, theme::semibold()),
        color,
        ..Default::default()
    };
    match n {
        Some(n) => {
            job.append(notes::pitch_class(n.midi, notation), 0.0, format(size));
            job.append(&notes::octave(n.midi).to_string(), 2.0, format(size * 0.45));
        }
        None => job.append("\u{2014}", 0.0, format(size)),
    }
    job
}

/// Full tuner screen filling the available space.
pub fn screen(ui: &mut Ui, snap: &Snapshot, view: &TunerView, notation: Notation) {
    let _ = snap; // Everything shown comes from `view`, refreshed by `update`.
    let size = ui.available_size().max(MIN_SIZE);
    let (full, _) = ui.allocate_exact_size(size, Sense::hover());

    let (gauge, harmonics, history) = if full.width() >= 1100.0 {
        let split = full.left() + full.width() * 0.55;
        let mid = full.center().y;
        (
            Rect::from_min_max(full.min, pos2(split - GAP / 2.0, full.bottom())),
            Rect::from_min_max(
                pos2(split + GAP / 2.0, full.top()),
                pos2(full.right(), mid - GAP / 2.0),
            ),
            Rect::from_min_max(pos2(split + GAP / 2.0, mid + GAP / 2.0), full.max),
        )
    } else {
        let split = full.top() + full.height() * 0.58;
        let mid = full.left() + full.width() * 0.42;
        (
            Rect::from_min_max(full.min, pos2(full.right(), split - GAP / 2.0)),
            Rect::from_min_max(
                pos2(full.left(), split + GAP / 2.0),
                pos2(mid - GAP / 2.0, full.bottom()),
            ),
            Rect::from_min_max(pos2(mid + GAP / 2.0, split + GAP / 2.0), full.max),
        )
    };

    let reference = format!(
        "{} = {} Hz",
        notes::note_name(69, notation),
        fr(f64::from(view.a4_hz), 0)
    );
    panel_at(ui, gauge, "Accordeur", &reference, |p, r| {
        paint_gauge(p, r, view, notation);
    });
    panel_at(ui, harmonics, "Harmoniques", "timbre du son", |p, r| {
        paint_harmonics(p, r, view);
    });
    panel_at(ui, history, "Historique de justesse", "10 s", |p, r| {
        paint_history(p, r, view);
    });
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
        ui.add_space(4.0);
        let (r, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        body(&ui.painter_at(r.expand(4.0)), r);
    });
}

fn polar(center: Pos2, r: f32, cents: f32) -> Pos2 {
    let a = cents.clamp(-50.0, 50.0) / 50.0 * SWEEP;
    center + r * vec2(a.sin(), -a.cos())
}

fn arc(p: &Painter, center: Pos2, r: f32, from: f32, to: f32, stroke: Stroke) {
    let steps = ((to - from).abs().ceil() as usize).max(2);
    let points = (0..=steps)
        .map(|i| polar(center, r, from + (to - from) * i as f32 / steps as f32))
        .collect();
    p.add(PathShape::line(points, stroke));
}

fn paint_gauge(p: &Painter, rect: Rect, view: &TunerView, notation: Notation) {
    let reading = view.reading();
    // Short, wide panels put the note on the left and the readouts on the right of the arc.
    let side = rect.width() >= 1.7 * rect.height() && rect.width() >= 600.0;
    let side_w = 190.0;
    let area = if side {
        rect.shrink2(vec2(side_w, 0.0))
    } else {
        rect
    };
    let readout_h = if side { 0.0 } else { 150.0 };
    let label_h = 34.0;
    let r = ((area.height() - readout_h - label_h - 16.0)
        .min((area.width() / 2.0 - 44.0) / SWEEP.sin()))
    .max(60.0);
    let block_h = label_h + r + 16.0 + readout_h;
    let top = rect.top() + ((rect.height() - block_h) / 2.0).max(0.0);
    let center = pos2(area.center().x, top + label_h + r);

    // In-tune wedge, then the colored scale band.
    let wedge: Vec<Pos2> = std::iter::once(center)
        .chain((0..=10).map(|i| polar(center, r, -IN_TUNE_CENTS + i as f32)))
        .collect();
    p.add(Shape::convex_polygon(
        wedge,
        SIGNAL.gamma_multiply(0.05),
        Stroke::NONE,
    ));
    let band = 6.0;
    for (from, to, color, alpha) in [
        (-50.0, -ALERT_CENTS, ALERT, 0.35),
        (-ALERT_CENTS, -IN_TUNE_CENTS, PEAK, 0.3),
        (IN_TUNE_CENTS, ALERT_CENTS, PEAK, 0.3),
        (ALERT_CENTS, 50.0, ALERT, 0.35),
    ] {
        arc(
            p,
            center,
            r,
            from,
            to,
            Stroke::new(band, color.gamma_multiply(alpha)),
        );
    }
    arc(
        p,
        center,
        r,
        -IN_TUNE_CENTS,
        IN_TUNE_CENTS,
        Stroke::new(band + 8.0, SIGNAL.gamma_multiply(0.12)),
    );
    arc(
        p,
        center,
        r,
        -IN_TUNE_CENTS,
        IN_TUNE_CENTS,
        Stroke::new(band, SIGNAL.gamma_multiply(0.9)),
    );
    arc(
        p,
        center,
        r - band / 2.0 - 1.0,
        -50.0,
        50.0,
        Stroke::new(1.0, BORDER),
    );

    // Ticks: minor every 5 cents, labelled major every 10.
    for c in (-50..=50).step_by(5) {
        let major = c % 10 == 0;
        let len = if c == 0 {
            14.0
        } else if major {
            10.0
        } else {
            5.0
        };
        let color = if c == 0 {
            TEXT
        } else if major {
            TEXT_SECONDARY
        } else {
            TEXT_MUTED
        };
        let r0 = r + band / 2.0 + 3.0;
        p.line_segment(
            [
                polar(center, r0, c as f32),
                polar(center, r0 + len, c as f32),
            ],
            Stroke::new(if major { 1.5 } else { 1.0 }, color.gamma_multiply(0.8)),
        );
        if major {
            p.text(
                polar(center, r0 + 24.0, c as f32),
                Align2::CENTER_CENTER,
                signed_label(c),
                theme::mono(11.0),
                if c == 0 { TEXT_SECONDARY } else { TEXT_MUTED },
            );
        }
    }

    // Needle with glow; muted and centered when idle.
    let live = state_color(view.needle_cents);
    let color = lerp_color(TEXT_MUTED, live, view.presence);
    let alpha = 0.35 + 0.65 * view.presence;
    let tip = polar(center, r + band / 2.0, view.needle_cents);
    let base = polar(center, 14.0, view.needle_cents);
    for (width, a) in [(18.0, 0.05), (11.0, 0.09), (6.0, 0.18)] {
        p.line_segment(
            [base, tip],
            Stroke::new(width, color.gamma_multiply(a * view.presence)),
        );
    }
    p.line_segment([base, tip], Stroke::new(2.0, color.gamma_multiply(alpha)));
    p.circle(
        center,
        8.0,
        PANEL_BG,
        Stroke::new(2.0, color.gamma_multiply(alpha)),
    );
    p.circle_filled(center, 3.0, color.gamma_multiply(alpha));

    // Note and readouts.
    let note_color = match reading {
        Some((_, n)) => state_color(n.cents),
        None => TEXT_MUTED,
    };
    let note_top = center.y + 18.0;
    let galley = p.layout_job(note_job(
        reading.as_ref().map(|(_, n)| n),
        notation,
        64.0,
        note_color,
    ));
    let note_pos = if side {
        pos2(rect.left() + side_w / 2.0, rect.center().y) - galley.size() / 2.0
    } else {
        pos2(center.x - galley.size().x / 2.0, note_top)
    };
    p.galley(note_pos, galley, note_color);

    let dash = || "\u{2014}".to_owned();
    let cols = [
        (
            "Fréquence",
            reading.map_or_else(dash, |(f, _)| hz_text(f)),
            TEXT,
        ),
        (
            "Écart",
            reading.map_or_else(dash, |(_, n)| cents_text(n.cents)),
            reading.map_or(TEXT_MUTED, |(_, n)| state_color(n.cents)),
        ),
        (
            "Cible",
            reading.map_or_else(dash, |(_, n)| hz_text(n.target_hz)),
            TEXT_SECONDARY,
        ),
    ];
    let width = rect.width().min(540.0);
    for (i, (label, value, color)) in cols.into_iter().enumerate() {
        let step = i as f32 - 1.0;
        let (x, y) = if side {
            (
                rect.right() - side_w / 2.0,
                rect.center().y - 22.0 + 60.0 * step,
            )
        } else {
            (center.x + width * step / 3.0, note_top + 92.0)
        };
        p.text(
            pos2(x, y),
            Align2::CENTER_TOP,
            label.to_uppercase(),
            FontId::new(10.5, theme::semibold()),
            TEXT_MUTED,
        );
        p.text(
            pos2(x, y + 16.0),
            Align2::CENTER_TOP,
            value,
            theme::mono(19.0),
            color,
        );
    }
}

fn paint_harmonics(p: &Painter, rect: Rect, view: &TunerView) {
    let plot = Rect::from_min_max(rect.min + vec2(30.0, 6.0), rect.max - vec2(2.0, 18.0));
    p.rect_filled(plot, 6, ANALYSIS_BG);
    let y_of = |db: f32| plot.top() + plot.height() * (db / HARMONIC_FLOOR_DB).clamp(0.0, 1.0);
    for db in (-60..=0).step_by(12) {
        let y = y_of(db as f32);
        p.hline(plot.x_range(), y, Stroke::new(1.0, GRID));
        p.text(
            pos2(plot.left() - 5.0, y),
            Align2::RIGHT_CENTER,
            signed_label(db),
            theme::mono(10.0),
            TEXT_MUTED,
        );
    }
    let slot = plot.width() / HARMONICS as f32;
    let bar_w = (slot * 0.62).max(2.0);
    for (i, &db) in view.harmonics.iter().enumerate() {
        let x = plot.left() + slot * (i as f32 + 0.5);
        if slot >= 22.0 || i % 2 == 0 {
            p.text(
                pos2(x, plot.bottom() + 4.0),
                Align2::CENTER_TOP,
                format!("H{}", i + 1),
                theme::mono(10.0),
                TEXT_MUTED,
            );
        }
        let top = y_of(db);
        if plot.bottom() - top < 0.5 {
            continue;
        }
        let bar = Rect::from_min_max(
            pos2(x - bar_w / 2.0, top),
            pos2(x + bar_w / 2.0, plot.bottom()),
        );
        let t = 1.0 - db / HARMONIC_FLOOR_DB;
        let mut mesh = Mesh::default();
        let top_color = lerp_color(METER_LOW, SIGNAL, t);
        mesh.colored_vertex(bar.left_bottom(), METER_LOW.gamma_multiply(0.6));
        mesh.colored_vertex(bar.right_bottom(), METER_LOW.gamma_multiply(0.6));
        mesh.colored_vertex(bar.right_top(), top_color);
        mesh.colored_vertex(bar.left_top(), top_color);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        p.add(mesh);
        p.hline(bar.x_range(), top, Stroke::new(2.0, top_color));
    }
}

fn paint_history(p: &Painter, rect: Rect, view: &TunerView) {
    let plot = Rect::from_min_max(rect.min + vec2(30.0, 6.0), rect.max - vec2(2.0, 18.0));
    p.rect_filled(plot, 6, ANALYSIS_BG);
    let y_of =
        |c: f32| plot.center().y - plot.height() / 2.0 * (c / HISTORY_RANGE).clamp(-1.0, 1.0);
    let x_of = |t: f64| plot.right() - plot.width() * ((view.now_s - t) / HISTORY_S) as f32;

    p.rect_filled(
        Rect::from_x_y_ranges(plot.x_range(), y_of(IN_TUNE_CENTS)..=y_of(-IN_TUNE_CENTS)),
        0,
        SIGNAL.gamma_multiply(0.07),
    );
    for c in [-20, -10, 0, 10, 20] {
        let y = y_of(c as f32);
        let color = if c == 0 { BORDER } else { GRID };
        p.hline(plot.x_range(), y, Stroke::new(1.0, color));
        p.text(
            pos2(plot.left() - 5.0, y),
            Align2::RIGHT_CENTER,
            signed_label(c),
            theme::mono(10.0),
            TEXT_MUTED,
        );
    }
    for s in (0..=10).step_by(2) {
        let x = x_of(view.now_s - f64::from(s));
        p.vline(
            x,
            plot.y_range(),
            Stroke::new(1.0, GRID.gamma_multiply(0.6)),
        );
        let label = if s == 0 {
            "0".to_owned()
        } else {
            format!("\u{2212}{s} s")
        };
        let align = if s == 10 {
            Align2::LEFT_TOP
        } else if s == 0 {
            Align2::RIGHT_TOP
        } else {
            Align2::CENTER_TOP
        };
        p.text(
            pos2(x, plot.bottom() + 4.0),
            align,
            label,
            theme::mono(10.0),
            TEXT_MUTED,
        );
    }

    // Segments colored by deviation; broken by gaps and note changes (±50 wrap).
    let mut prev: Option<(Pos2, f32)> = None;
    for &(t, cents) in &view.history {
        prev = cents.map(|c| {
            let pt = pos2(x_of(t), y_of(c));
            if let Some((q, pc)) = prev.filter(|(_, pc)| (c - pc).abs() < 30.0) {
                p.line_segment([q, pt], Stroke::new(1.6, state_color(0.5 * (c + pc))));
            }
            (pt, c)
        });
    }
}

/// Compact readout for the overview column: note, Hz, cents, and a small deviation bar.
/// Draws content only; the caller provides the panel and its title.
pub fn compact(ui: &mut Ui, snap: &Snapshot, view: &TunerView, notation: Notation) {
    let _ = snap;
    let reading = view.reading();
    let color = reading.map_or(TEXT_MUTED, |(_, n)| state_color(n.cents));
    ui.horizontal(|ui| {
        let job = note_job(reading.as_ref().map(|(_, n)| n), notation, 32.0, color);
        ui.add_sized(vec2(84.0, 42.0), egui::Label::new(job));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let dash = || "\u{2014}".to_owned();
            ui.label(
                RichText::new(reading.map_or_else(dash, |(f, _)| hz_text(f)))
                    .font(theme::mono(14.0))
                    .color(TEXT),
            );
            ui.label(
                RichText::new(reading.map_or_else(dash, |(_, n)| cents_text(n.cents)))
                    .font(theme::mono(13.0))
                    .color(color),
            );
        });
    });

    // −50..+50 strip with the in-tune zone and a marker.
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
    let p = ui.painter_at(rect.expand(2.0));
    let x_of = |c: f32| rect.center().x + rect.width() / 2.0 * (c / 50.0).clamp(-1.0, 1.0);
    p.rect_filled(rect, 3, ANALYSIS_BG);
    p.rect_filled(
        Rect::from_x_y_ranges(x_of(-IN_TUNE_CENTS)..=x_of(IN_TUNE_CENTS), rect.y_range()),
        0,
        SIGNAL.gamma_multiply(0.35),
    );
    p.vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0, TEXT_MUTED),
    );
    if view.presence > 0.01 {
        let x = x_of(view.needle_cents);
        let c = state_color(view.needle_cents).gamma_multiply(view.presence);
        p.vline(x, rect.y_range(), Stroke::new(6.0, c.gamma_multiply(0.15)));
        p.vline(x, rect.y_range(), Stroke::new(2.0, c));
    }
}

/// Settings panel. Returns true when `pitch` (engine side) changed.
pub fn settings_ui(
    ui: &mut Ui,
    view: &mut TunerView,
    pitch: &mut PitchSettings,
    notation: &mut Notation,
) -> bool {
    let mut changed = false;

    label(ui, "La4 de référence");
    ui.scope(|ui| {
        ui.style_mut().override_font_id = Some(theme::mono(12.0));
        ui.add(
            egui::Slider::new(&mut view.a4_hz, 415.0..=466.0)
                .step_by(1.0)
                .custom_formatter(|v, _| fr(v, 0))
                .suffix(" Hz"),
        );
    });

    label(ui, "Notation");
    segmented(
        ui,
        notation,
        &[(Notation::French, "Do Ré Mi"), (Notation::English, "C D E")],
    );

    label(ui, "Plage");
    changed |= segmented(
        ui,
        &mut pitch.range,
        &[
            (PitchRange::Auto, "Auto"),
            (PitchRange::Bass, "Basse 30–500 Hz"),
            (PitchRange::Lead, "Lead 80–4000 Hz"),
        ],
    );

    label(ui, "Algorithme");
    changed |= segmented(
        ui,
        &mut pitch.algorithm,
        &[
            (Algorithm::Yin, "YIN"),
            (Algorithm::Autocorrelation, "Autocorrélation"),
            (Algorithm::FftPeak, "Pic FFT"),
        ],
    );

    label(ui, "Canal");
    changed |= segmented(
        ui,
        &mut pitch.channel,
        &[
            (ChannelMode::Sum, "L+R"),
            (ChannelMode::Left, "L"),
            (ChannelMode::Right, "R"),
        ],
    );
    changed
}

fn label(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).color(TEXT_MUTED));
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use auralis_dsp::pitch::Pitch;

    fn snap(freq_hz: Option<f32>) -> Snapshot {
        Snapshot {
            pitch: freq_hz.map(|freq_hz| Pitch {
                freq_hz,
                clarity: 0.95,
            }),
            ..Snapshot::default()
        }
    }

    #[test]
    fn needle_settles_then_fades_and_history_expires() {
        let mut view = TunerView::default();
        // La2 at +10 cents for 1 s.
        let f = 110.0 * (10.0f32 / 1200.0).exp2();
        let mut t = 0.0;
        while t < 1.0 {
            view.update(&snap(Some(f)), t);
            t += 1.0 / 60.0;
        }
        let (_, n) = view.reading().expect("pitch held");
        assert_eq!(n.midi, 45);
        assert!((view.needle_cents - 10.0).abs() < 0.1);
        assert!(view.presence > 0.99);

        // Silence: reading drops after the hold, needle returns to 0, history keeps gaps.
        while t < 12.0 {
            view.update(&snap(None), t);
            t += 1.0 / 60.0;
        }
        assert!(view.reading().is_none());
        assert!(view.needle_cents.abs() < 0.1);
        assert!(view.history.iter().all(|(_, c)| c.is_none()));
        assert!(view.now_s - view.history.front().unwrap().0 <= HISTORY_S);
    }

    #[test]
    fn cents_follow_reference() {
        let mut view = TunerView {
            a4_hz: 442.0,
            ..TunerView::default()
        };
        view.update(&snap(Some(110.0)), 0.0);
        let (_, n) = view.reading().unwrap();
        // 110 Hz is 1200·log2(110/110.5) ≈ −7.85 cents against La4 = 442 Hz.
        assert!((n.cents + 7.85).abs() < 0.05);
    }
}
