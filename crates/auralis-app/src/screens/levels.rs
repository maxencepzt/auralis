//! Levels & LUFS screen: L, R, Mid, Side bars, loudness values, 60 s history, settings.

use auralis_dsp::level::{Ballistics, SILENCE_DB, to_db};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Mesh, Painter, Pos2, Rect, RichText, Sense,
    Shape, Stroke, Ui, UiBuilder, epaint::PathShape, pos2, vec2,
};

use crate::engine::{LOUDNESS_HISTORY, LOUDNESS_HISTORY_HZ, Snapshot};
use crate::theme::{
    self, ALERT, ANALYSIS_BG, BORDER, GRID, METER_LOW, PEAK, SIGNAL, TEXT, TEXT_MUTED,
    TEXT_SECONDARY, fr,
};
use crate::widgets::{METER_MIN_DB, segmented};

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

impl Scale {
    /// dB added to a dBFS value to read it on this scale.
    fn offset(self) -> f32 {
        match self {
            Scale::Dbfs => 0.0,
            Scale::K14 => 14.0,
            Scale::K20 => 20.0,
        }
    }

    /// Amber and red zone starts in dBFS (K-system: amber from 0 K, red from +4 K).
    fn zones(self) -> (f32, f32) {
        match self {
            Scale::Dbfs => (-18.0, -6.0),
            k => (-k.offset(), 4.0 - k.offset()),
        }
    }

    /// Labelled ticks, in this scale's units.
    fn ticks(self) -> &'static [f32] {
        match self {
            Scale::Dbfs => &[0.0, -6.0, -12.0, -18.0, -24.0, -36.0, -48.0, -60.0],
            Scale::K14 => &[14.0, 8.0, 4.0, 0.0, -4.0, -10.0, -20.0, -30.0, -40.0],
            Scale::K20 => &[20.0, 12.0, 8.0, 4.0, 0.0, -10.0, -20.0, -30.0, -40.0],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Scale::Dbfs => "dBFS",
            Scale::K14 => "K-14",
            Scale::K20 => "K-20",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Hold {
    OneSecond,
    #[default]
    ThreeSeconds,
    Infinite,
}

impl Hold {
    fn seconds(self) -> f32 {
        match self {
            Hold::OneSecond => 1.0,
            Hold::ThreeSeconds => 3.0,
            Hold::Infinite => f32::INFINITY,
        }
    }
}

/// Meter fall speed (spec: about 12 dB/s).
const FALL_DB_PER_S: f32 = 12.0;
/// Numeric readouts refresh at 8 Hz so digits stay readable.
const READOUT_PERIOD_S: f32 = 0.125;
const TOLERANCE_LU: f32 = 1.0;
const HISTORY_SPAN_LU: f32 = 36.0;
const MIN_SIZE: egui::Vec2 = vec2(700.0, 450.0);
const GAP: f32 = 12.0;
/// Bars in display order: L, R, Mid, Side.
const BARS: [(&str, Color32); 4] = [
    ("L", SIGNAL),
    ("R", PEAK),
    ("M", TEXT_SECONDARY),
    ("S", TEXT_SECONDARY),
];

/// Values shown as digits, sampled at [`READOUT_PERIOD_S`].
#[derive(Clone, Copy)]
struct Readouts {
    momentary: Option<f32>,
    short_term: Option<f32>,
    integrated: Option<f32>,
    integrated_s: f32,
    lra: Option<f32>,
    true_peak: f32,
    bar_peak: [f32; 4],
    bar_rms: [f32; 4],
}

/// UI-side levels state: settings, meter ballistics and held peaks.
pub struct LevelsView {
    pub target: Target,
    pub scale: Scale,
    pub hold: Hold,
    rms: [Ballistics; 4],
    peak: [Ballistics; 4],
    /// Displayed (held or falling) peak per bar, dBFS.
    peak_db: [f32; 4],
    hold_db: [f32; 4],
    hold_age_s: [f32; 4],
    rms_db: [f32; 4],
    readouts: Readouts,
    readout_age_s: f32,
}

impl Default for LevelsView {
    fn default() -> Self {
        Self {
            target: Target::default(),
            scale: Scale::default(),
            hold: Hold::default(),
            rms: std::array::from_fn(|_| Ballistics::new(FALL_DB_PER_S)),
            peak: std::array::from_fn(|_| Ballistics::new(FALL_DB_PER_S)),
            peak_db: [SILENCE_DB; 4],
            hold_db: [SILENCE_DB; 4],
            hold_age_s: [0.0; 4],
            rms_db: [SILENCE_DB; 4],
            readouts: Readouts {
                momentary: None,
                short_term: None,
                integrated: None,
                integrated_s: 0.0,
                lra: None,
                true_peak: SILENCE_DB,
                bar_peak: [SILENCE_DB; 4],
                bar_rms: [SILENCE_DB; 4],
            },
            readout_age_s: f32::INFINITY,
        }
    }
}

impl LevelsView {
    /// Call every frame, even when the screen is hidden (ballistics, held peaks).
    pub fn update(&mut self, snap: &Snapshot, dt_s: f32) {
        let dt = dt_s.clamp(0.0, 0.1);
        let peaks = [
            snap.peak[0],
            snap.peak[1],
            snap.mid_side_peak[0],
            snap.mid_side_peak[1],
        ];
        let rms = [
            snap.rms[0],
            snap.rms[1],
            snap.mid_side_rms[0],
            snap.mid_side_rms[1],
        ];
        let hold_s = self.hold.seconds();
        for i in 0..4 {
            self.rms_db[i] = self.rms[i].update(to_db(rms[i]), dt);
            let p = to_db(peaks[i]);
            if p >= self.peak_db[i] {
                self.hold_db[i] = p;
                self.hold_age_s[i] = 0.0;
            } else {
                self.hold_age_s[i] += dt;
            }
            // While held, the ballistics are fed the held value; afterwards they fall.
            let target = if self.hold_age_s[i] < hold_s {
                self.hold_db[i]
            } else {
                p
            };
            self.peak_db[i] = self.peak[i].update(target, dt);
        }

        self.readout_age_s += dt;
        if self.readout_age_s >= READOUT_PERIOD_S {
            self.readout_age_s = 0.0;
            self.readouts = Readouts {
                momentary: snap.momentary_lufs,
                short_term: snap.short_term_lufs,
                integrated: snap.integrated_lufs,
                integrated_s: snap.integrated_s,
                lra: snap.loudness_range_lu,
                true_peak: snap.true_peak_max_db,
                bar_peak: self.peak_db,
                bar_rms: self.rms_db,
            };
        }
    }

    fn reset_peaks(&mut self) {
        self.hold_db = [SILENCE_DB; 4];
        self.hold_age_s = [f32::INFINITY; 4];
    }
}

fn zone_color(db: f32, scale: Scale) -> Color32 {
    let (amber, red) = scale.zones();
    if db > red {
        ALERT
    } else if db > amber {
        PEAK
    } else {
        SIGNAL
    }
}

fn db_to_y(rect: Rect, db: f32) -> f32 {
    let t = ((db - METER_MIN_DB) / -METER_MIN_DB).clamp(0.0, 1.0);
    rect.bottom() - t * rect.height()
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn dash() -> String {
    "\u{2014}".to_owned()
}

/// Value on the current scale ("+4" style for K values, no sign for dBFS).
fn scale_text(db: f32, scale: Scale, decimals: usize) -> String {
    if db <= METER_MIN_DB {
        return dash();
    }
    signed(db + scale.offset(), scale, decimals)
}

fn signed(v: f32, scale: Scale, decimals: usize) -> String {
    let sign = if scale != Scale::Dbfs && v >= 0.05 {
        "+"
    } else {
        ""
    };
    format!("{sign}{}", fr(f64::from(v), decimals))
}

fn lufs_text(v: Option<f32>) -> String {
    v.map_or_else(dash, |v| fr(f64::from(v), 1))
}

fn duration_text(s: f32) -> String {
    let s = s.max(0.0) as u32;
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// Full Levels & LUFS screen filling the available space.
pub fn screen(ui: &mut Ui, snap: &Snapshot, view: &LevelsView) {
    let size = ui.available_size().max(MIN_SIZE);
    let (full, _) = ui.allocate_exact_size(size, Sense::hover());

    let meters_w = (full.width() * 0.34).clamp(260.0, 420.0);
    let meters = Rect::from_min_max(full.min, pos2(full.left() + meters_w, full.bottom()));
    let right_x = meters.right() + GAP;
    let values_h = 212.0;
    let values = Rect::from_min_max(
        pos2(right_x, full.top()),
        pos2(full.right(), full.top() + values_h),
    );
    let history = Rect::from_min_max(pos2(right_x, values.bottom() + GAP), full.max);

    panel_at(ui, meters, "Niveaux", view.scale.label(), |p, r| {
        paint_meters(p, r, snap, view, 4);
    });
    let target = match view.target.lufs() {
        Some(t) => format!("cible {} LUFS", fr(f64::from(t), 0)),
        None => "sans cible".to_owned(),
    };
    panel_at(ui, values, "Loudness", &target, |p, r| {
        paint_values(p, r, view);
    });
    panel_at(ui, history, "Historique", "60 s", |p, r| {
        paint_history(p, r, snap, view.target.lufs());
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

/// Scale column plus `n` bars (2: L/R, 4: L/R/M/S), with clip counters, held peak values
/// above and labels (and RMS values when there is room) below.
fn paint_meters(p: &Painter, rect: Rect, snap: &Snapshot, view: &LevelsView, n: usize) {
    let scale = view.scale;
    let full = n == 4;
    let header_h = 40.0;
    let footer_h = if full { 40.0 } else { 22.0 };
    let scale_w = 30.0;
    let bars = Rect::from_min_max(
        pos2(rect.left() + scale_w + 6.0, rect.top() + header_h),
        pos2(rect.right(), rect.bottom() - footer_h),
    );

    let (pair_gap, group_gap) = if full { (8.0, 26.0) } else { (12.0, 0.0) };
    let gaps = pair_gap * (n / 2) as f32 + group_gap * (n / 2 - 1) as f32;
    let bar_w = ((bars.width() - gaps) / n as f32).min(if full { 46.0 } else { 26.0 });
    let group_w = bar_w * n as f32 + gaps;
    let x0 = if full {
        bars.left() + (bars.width() - group_w) / 2.0
    } else {
        bars.left()
    };
    let bar_x = |i: usize| {
        x0 + i as f32 * bar_w + pair_gap * (i - i / 2) as f32 + { group_gap * (i / 2) as f32 }
    };

    // Scale labels, with faint guides across the whole group.
    let group = Rect::from_x_y_ranges(x0..=x0 + group_w, bars.y_range());
    let mut last_label_y = f32::NEG_INFINITY;
    let zero_y = db_to_y(bars, -scale.offset());
    for &v in scale.ticks() {
        let db = v - scale.offset();
        let y = db_to_y(bars, db);
        let zero = v == 0.0 && scale != Scale::Dbfs;
        p.hline(
            group.x_range(),
            y,
            Stroke::new(
                1.0,
                if zero {
                    BORDER
                } else {
                    GRID.gamma_multiply(0.7)
                },
            ),
        );
        // Short bars (compact) drop labels that would overlap, but keep the K zero.
        if !zero && (y - last_label_y < 12.0 || (scale != Scale::Dbfs && (y - zero_y).abs() < 12.0))
        {
            continue;
        }
        last_label_y = y;
        p.text(
            pos2(rect.left() + scale_w, y),
            Align2::RIGHT_CENTER,
            signed(v, scale, 0),
            theme::mono(10.0),
            if zero { TEXT_SECONDARY } else { TEXT_MUTED },
        );
    }

    let r = &view.readouts;
    for (i, &(label, color)) in BARS.iter().take(n).enumerate() {
        let x = bar_x(i);
        let bar = Rect::from_x_y_ranges(x..=x + bar_w, bars.y_range());
        paint_bar(p, bar, view.rms_db[i], view.peak_db[i], scale);

        // Clip counter (L/R only), then held peak value.
        if i < 2 {
            let clips = snap.clips[i];
            let cr = Rect::from_x_y_ranges(bar.x_range(), rect.top()..=rect.top() + 16.0);
            let (fill, text, stroke) = if clips > 0 {
                (ALERT, TEXT, ALERT)
            } else {
                (ANALYSIS_BG, TEXT_MUTED, BORDER)
            };
            p.rect(
                cr,
                3,
                fill,
                Stroke::new(1.0, stroke),
                egui::StrokeKind::Inside,
            );
            let count = if clips > 999 {
                "999+".to_owned()
            } else {
                clips.to_string()
            };
            p.text(
                cr.center(),
                Align2::CENTER_CENTER,
                count,
                theme::mono(10.0),
                text,
            );
        }
        let peak = r.bar_peak[i];
        p.text(
            pos2(bar.center().x, bar.top() - 9.0),
            Align2::CENTER_BOTTOM,
            scale_text(peak, scale, 1),
            theme::mono(if full { 11.0 } else { 10.0 }),
            if peak > scale.zones().1 {
                zone_color(peak, scale)
            } else {
                TEXT_SECONDARY
            },
        );

        p.text(
            pos2(bar.center().x, bar.bottom() + 5.0),
            Align2::CENTER_TOP,
            label,
            FontId::new(12.0, theme::semibold()),
            color,
        );
        if full {
            p.text(
                pos2(bar.center().x, bar.bottom() + 22.0),
                Align2::CENTER_TOP,
                scale_text(r.bar_rms[i], scale, 1),
                theme::mono(10.0),
                TEXT_MUTED,
            );
        }
    }
    if full {
        p.text(
            pos2(rect.left() + scale_w, bars.bottom() + 22.0),
            Align2::RIGHT_TOP,
            "RMS",
            theme::mono(10.0),
            TEXT_MUTED,
        );
        p.text(
            pos2(rect.left() + scale_w, bars.top() - 9.0),
            Align2::RIGHT_BOTTOM,
            "Crête",
            theme::mono(10.0),
            TEXT_MUTED,
        );
    }
}

/// One bar: dim zone track, RMS gradient fill, held peak line with glow.
fn paint_bar(p: &Painter, rect: Rect, rms_db: f32, peak_db: f32, scale: Scale) {
    let (amber, red) = scale.zones();
    p.rect_filled(rect, 3, ANALYSIS_BG);
    for (lo, hi, c) in [
        (METER_MIN_DB, amber, METER_LOW),
        (amber, red, PEAK),
        (red, 0.0, ALERT),
    ] {
        let r = Rect::from_x_y_ranges(rect.x_range(), db_to_y(rect, hi)..=db_to_y(rect, lo));
        p.rect_filled(r, 0, c.gamma_multiply(0.07));
    }

    // Gradient segments (bottom dB, top dB, bottom color, top color), clipped at the RMS level.
    let mut mesh = Mesh::default();
    for (lo, hi, c_lo, c_hi) in [
        (METER_MIN_DB, amber, METER_LOW, SIGNAL),
        (amber, red, PEAK, PEAK),
        (red, 0.0, ALERT, ALERT),
    ] {
        let top = hi.min(rms_db);
        if top <= lo {
            break;
        }
        let c_top = lerp_color(c_lo, c_hi, (top - lo) / (hi - lo));
        let (y0, y1) = (db_to_y(rect, lo), db_to_y(rect, top));
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(pos2(rect.left(), y0), c_lo);
        mesh.colored_vertex(pos2(rect.right(), y0), c_lo);
        mesh.colored_vertex(pos2(rect.right(), y1), c_top);
        mesh.colored_vertex(pos2(rect.left(), y1), c_top);
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    }
    p.add(mesh);

    // Zone boundaries stay visible over the fill.
    for db in [amber, red] {
        p.hline(
            rect.x_range(),
            db_to_y(rect, db),
            Stroke::new(1.0, ANALYSIS_BG.gamma_multiply(0.8)),
        );
    }

    if peak_db > METER_MIN_DB {
        let y = db_to_y(rect, peak_db);
        let c = zone_color(peak_db, scale);
        p.hline(rect.x_range(), y, Stroke::new(6.0, c.gamma_multiply(0.15)));
        p.hline(rect.x_range(), y, Stroke::new(2.0, c));
    }
}

/// Readout tile: label, aside, value, unit, value color.
type Tile = (&'static str, String, String, &'static str, Color32);

/// Two rows of three readouts: momentary, short-term, integrated; true peak, LRA, deviation.
fn paint_values(p: &Painter, rect: Rect, view: &LevelsView) {
    let r = &view.readouts;
    let target = view.target.lufs();
    let deviation = target.zip(r.integrated).map(|(t, i)| i - t);
    let tp_valid = r.true_peak > SILENCE_DB + 1.0;
    let rows: [[Tile; 3]; 2] = [
        [
            (
                "Momentané",
                "400 ms".into(),
                lufs_text(r.momentary),
                "LUFS",
                TEXT,
            ),
            (
                "Court terme",
                "3 s".into(),
                lufs_text(r.short_term),
                "LUFS",
                TEXT,
            ),
            (
                "Intégré",
                duration_text(r.integrated_s),
                lufs_text(r.integrated),
                "LUFS",
                SIGNAL,
            ),
        ],
        [
            (
                "True peak max",
                String::new(),
                if tp_valid {
                    fr(f64::from(r.true_peak), 1)
                } else {
                    dash()
                },
                "dBTP",
                if tp_valid && r.true_peak > -1.0 {
                    ALERT
                } else {
                    TEXT
                },
            ),
            (
                "LRA",
                String::new(),
                r.lra.map_or_else(dash, |v| fr(f64::from(v), 1)),
                "LU",
                TEXT,
            ),
            (
                "Écart à la cible",
                "intégré".into(),
                match deviation {
                    Some(d) => {
                        let sign = if d >= 0.05 { "+" } else { "" };
                        format!("{sign}{}", fr(f64::from(d), 1))
                    }
                    None => dash(),
                },
                "LU",
                match deviation {
                    Some(d) if d.abs() <= TOLERANCE_LU => SIGNAL,
                    Some(_) => PEAK,
                    None => TEXT_MUTED,
                },
            ),
        ],
    ];

    let col_w = rect.width() / 3.0;
    let split = rect.top() + rect.height() * 0.56;
    p.hline(rect.x_range(), split, Stroke::new(1.0, GRID));
    for (row, cells) in rows.into_iter().enumerate() {
        let (top, row_h) = if row == 0 {
            (rect.top(), split - rect.top())
        } else {
            (split, rect.bottom() - split)
        };
        // Digits shrink with the column so "−14,4 LUFS" always fits.
        let big = (col_w * 0.2).clamp(18.0, 30.0);
        let size = if row == 0 { big } else { big * 0.75 };
        for (col, (label, aside, value, unit, color)) in cells.into_iter().enumerate() {
            let left = rect.left() + col_w * col as f32;
            if col > 0 {
                p.vline(left, top + 8.0..=top + row_h - 8.0, Stroke::new(1.0, GRID));
            }
            let x = left + if col > 0 { 14.0 } else { 0.0 };
            let y = top + 10.0;
            let label_r = p.text(
                pos2(x, y),
                Align2::LEFT_TOP,
                label.to_uppercase(),
                FontId::new(10.5, theme::semibold()),
                TEXT_MUTED,
            );
            let aside = p.layout_no_wrap(aside, theme::mono(10.0), TEXT_MUTED);
            let aside_x = left + col_w - 12.0 - aside.size().x;
            if aside_x > label_r.right() + 8.0 {
                p.galley(pos2(aside_x, y), aside, TEXT_MUTED);
            }
            let muted = value == dash();
            let galley = p.layout_no_wrap(
                value,
                theme::mono(size),
                if muted { TEXT_MUTED } else { color },
            );
            let vy = y + 18.0;
            let w = galley.size().x;
            let h = galley.size().y;
            p.galley(pos2(x, vy), galley, TEXT);
            p.text(
                pos2(x + w + 5.0, vy + h - 3.0),
                Align2::LEFT_BOTTOM,
                unit,
                theme::mono(11.0),
                TEXT_MUTED,
            );
        }
    }
}

/// Short-term (cyan, glow and fill) and momentary (faint) over 60 s, with the ±1 LU band.
fn paint_history(p: &Painter, rect: Rect, snap: &Snapshot, target: Option<f32>) {
    let plot = Rect::from_min_max(rect.min + vec2(34.0, 6.0), rect.max - vec2(2.0, 18.0));
    p.rect_filled(plot, 6, ANALYSIS_BG);
    let top = (target.unwrap_or(-14.0) + 12.0).min(0.0);
    let lo = top - HISTORY_SPAN_LU;
    let y_of =
        |l: f32| plot.bottom() - plot.height() * ((l - lo) / HISTORY_SPAN_LU).clamp(0.0, 1.0);
    let span_s = LOUDNESS_HISTORY as f32 / LOUDNESS_HISTORY_HZ;
    let x_of = |i: usize| plot.left() + plot.width() * i as f32 / (LOUDNESS_HISTORY - 1) as f32;

    let mut v = (lo / 6.0).ceil() * 6.0;
    while v <= top {
        let y = y_of(v);
        p.hline(plot.x_range(), y, Stroke::new(1.0, GRID));
        p.text(
            pos2(plot.left() - 5.0, y),
            Align2::RIGHT_CENTER,
            fr(f64::from(v), 0),
            theme::mono(10.0),
            TEXT_MUTED,
        );
        v += 6.0;
    }
    p.text(
        pos2(plot.left() - 5.0, plot.bottom() + 4.0),
        Align2::RIGHT_TOP,
        "LUFS",
        theme::mono(10.0),
        TEXT_MUTED,
    );
    for s in (0..=span_s as u32).step_by(10) {
        let x = plot.right() - plot.width() * s as f32 / span_s;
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
        let align = if s == 0 {
            Align2::RIGHT_TOP
        } else if s as f32 >= span_s {
            Align2::LEFT_TOP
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

    if let Some(t) = target {
        p.rect_filled(
            Rect::from_x_y_ranges(
                plot.x_range(),
                y_of(t + TOLERANCE_LU)..=y_of(t - TOLERANCE_LU),
            ),
            0,
            PEAK.gamma_multiply(0.10),
        );
        let y = y_of(t);
        p.extend(Shape::dashed_line(
            &[pos2(plot.left(), y), pos2(plot.right(), y)],
            Stroke::new(1.0, PEAK.gamma_multiply(0.7)),
            6.0,
            4.0,
        ));
    }

    let [momentary, short_term] = &snap.loudness_history;
    let runs = |values: &[f32]| -> Vec<Vec<Pos2>> {
        let mut runs = vec![Vec::new()];
        for (i, &v) in values.iter().enumerate() {
            if v.is_finite() {
                runs.last_mut().unwrap().push(pos2(x_of(i), y_of(v)));
            } else if !runs.last().unwrap().is_empty() {
                runs.push(Vec::new());
            }
        }
        runs.retain(|r| r.len() > 1);
        runs
    };

    for run in runs(momentary) {
        p.add(PathShape::line(
            run,
            Stroke::new(1.0, SIGNAL.gamma_multiply(0.35)),
        ));
    }

    let st_runs = runs(short_term);
    // Fill fading to transparent towards the bottom of the plot.
    let mut mesh = Mesh::default();
    for run in &st_runs {
        for w in run.windows(2) {
            let i = mesh.vertices.len() as u32;
            for q in [w[0], w[1]] {
                let frac = (plot.bottom() - q.y) / plot.height();
                mesh.colored_vertex(q, SIGNAL.gamma_multiply(0.20 * frac));
            }
            mesh.colored_vertex(pos2(w[1].x, plot.bottom()), Color32::TRANSPARENT);
            mesh.colored_vertex(pos2(w[0].x, plot.bottom()), Color32::TRANSPARENT);
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i, i + 2, i + 3);
        }
    }
    p.add(mesh);
    for run in st_runs {
        p.add(PathShape::line(
            run.clone(),
            Stroke::new(5.0, SIGNAL.gamma_multiply(0.10)),
        ));
        p.add(PathShape::line(run, Stroke::new(1.8, SIGNAL)));
    }
    if let Some(&last) = short_term.last().filter(|v| v.is_finite()) {
        let pt = pos2(plot.right(), y_of(last));
        p.circle_filled(pt, 6.0, SIGNAL.gamma_multiply(0.18));
        p.circle_filled(pt, 3.0, SIGNAL);
    }

    // Legend, top left.
    let mut x = plot.left() + 10.0;
    let y = plot.top() + 12.0;
    for (label, stroke) in [
        ("Court terme", Stroke::new(1.8, SIGNAL)),
        ("Momentané", Stroke::new(1.0, SIGNAL.gamma_multiply(0.5))),
    ] {
        p.line_segment([pos2(x, y), pos2(x + 14.0, y)], stroke);
        let r = p.text(
            pos2(x + 20.0, y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(11.0),
            TEXT_SECONDARY,
        );
        x = r.right() + 16.0;
    }
    if let Some(t) = target {
        let band = Rect::from_min_size(pos2(x, y - 4.0), vec2(14.0, 8.0));
        p.rect_filled(band, 0, PEAK.gamma_multiply(0.25));
        p.hline(band.x_range(), y, Stroke::new(1.0, PEAK));
        p.text(
            pos2(x + 20.0, y),
            Align2::LEFT_CENTER,
            format!("Cible {} LUFS ±1 LU", fr(f64::from(t), 0)),
            FontId::proportional(11.0),
            TEXT_SECONDARY,
        );
    }
}

/// Overview column (~300 px wide): L/R bars plus momentary, short-term, integrated and
/// true peak values. Draws content only; the caller provides the panel and its title.
pub fn compact(ui: &mut Ui, snap: &Snapshot, view: &LevelsView) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 214.0), Sense::hover());
    let p = ui.painter_at(rect.expand(4.0));
    let bars_w = 30.0 + 6.0 + 2.0 * 26.0 + 2.0 * 12.0;
    paint_meters(
        &p,
        Rect::from_min_max(rect.min, pos2(rect.left() + bars_w, rect.bottom())),
        snap,
        view,
        2,
    );

    let r = &view.readouts;
    let tp_valid = r.true_peak > SILENCE_DB + 1.0;
    let rows = [
        ("Momentané", lufs_text(r.momentary), "LUFS", TEXT),
        ("Court terme", lufs_text(r.short_term), "LUFS", TEXT),
        ("Intégré", lufs_text(r.integrated), "LUFS", SIGNAL),
        (
            "True peak",
            if tp_valid {
                fr(f64::from(r.true_peak), 1)
            } else {
                dash()
            },
            "dBTP",
            if tp_valid && r.true_peak > -1.0 {
                ALERT
            } else {
                TEXT
            },
        ),
    ];
    let left = rect.left() + bars_w + 16.0;
    let right = rect.right();
    let row_h = rect.height() / rows.len() as f32;
    for (i, (label, value, unit, color)) in rows.into_iter().enumerate() {
        let top = rect.top() + row_h * i as f32;
        if i > 0 {
            p.hline(left..=right, top, Stroke::new(1.0, GRID));
        }
        p.text(
            pos2(left, top + 8.0),
            Align2::LEFT_TOP,
            label.to_uppercase(),
            FontId::new(10.0, theme::semibold()),
            TEXT_MUTED,
        );
        if label == "Intégré" {
            p.text(
                pos2(right, top + 8.0),
                Align2::RIGHT_TOP,
                duration_text(r.integrated_s),
                theme::mono(10.0),
                TEXT_MUTED,
            );
        }
        let unit_r = p.text(
            pos2(right, top + row_h - 8.0),
            Align2::RIGHT_BOTTOM,
            unit,
            theme::mono(10.0),
            TEXT_MUTED,
        );
        let muted = value == dash();
        p.text(
            pos2(unit_r.left() - 5.0, top + row_h - 5.0),
            Align2::RIGHT_BOTTOM,
            value,
            theme::mono(20.0),
            if muted { TEXT_MUTED } else { color },
        );
    }
}

/// Settings panel. Returns true when the user asked to reset the integrated measurement.
pub fn settings_ui(ui: &mut Ui, view: &mut LevelsView) -> bool {
    label(ui, "Cible");
    // Two rows: the four labels do not fit the ~300 px settings column on one line.
    segmented(
        ui,
        &mut view.target,
        &[
            (Target::Streaming, "Streaming \u{2212}14"),
            (Target::Club, "Club \u{2212}9"),
        ],
    );
    segmented(
        ui,
        &mut view.target,
        &[
            (Target::Broadcast, "Broadcast EBU \u{2212}23"),
            (Target::None, "Aucune"),
        ],
    );

    label(ui, "Échelle");
    segmented(
        ui,
        &mut view.scale,
        &[
            (Scale::Dbfs, "dBFS"),
            (Scale::K14, "K-14"),
            (Scale::K20, "K-20"),
        ],
    );

    label(ui, "Maintien des crêtes");
    segmented(
        ui,
        &mut view.hold,
        &[
            (Hold::OneSecond, "1 s"),
            (Hold::ThreeSeconds, "3 s"),
            (Hold::Infinite, "Infini"),
        ],
    );

    ui.add_space(12.0);
    let reset = ui.button("Remettre à zéro l'intégré").clicked();
    if reset {
        // Clips restart with the loudness measurement; held peaks follow.
        view.reset_peaks();
    }
    reset
}

fn label(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).color(TEXT_MUTED));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(view: &mut LevelsView, peak: f32, seconds: f32) {
        let snap = Snapshot {
            peak: [peak; 2],
            ..Snapshot::default()
        };
        let steps = (seconds * 100.0).round() as usize;
        for _ in 0..steps {
            view.update(&snap, 0.01);
        }
    }

    #[test]
    fn peak_holds_then_falls_at_12_db_per_s() {
        let mut view = LevelsView {
            hold: Hold::OneSecond,
            ..LevelsView::default()
        };
        run(&mut view, 0.5, 0.1); // ≈ −6 dBFS
        let held = view.peak_db[0];
        assert!((held - to_db(0.5)).abs() < 1e-3);
        run(&mut view, 0.0, 0.9);
        assert_eq!(view.peak_db[0], held);
        run(&mut view, 0.0, 1.1);
        // Held for 1 s, then about 1 s of fall.
        assert!((held - view.peak_db[0] - FALL_DB_PER_S).abs() < 1.5);

        view.hold = Hold::Infinite;
        run(&mut view, 0.5, 0.1);
        run(&mut view, 0.0, 10.0);
        assert_eq!(view.peak_db[0], held);
    }

    #[test]
    fn k_scale_moves_zones_and_labels() {
        assert_eq!(Scale::K20.zones(), (-20.0, -16.0));
        assert_eq!(scale_text(-20.0, Scale::K20, 0), "0");
        assert_eq!(scale_text(-16.0, Scale::K20, 0), "+4");
        assert_eq!(scale_text(-6.0, Scale::Dbfs, 0), "\u{2212}6");
    }
}
