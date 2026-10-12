//! Oscilloscope screen: 10 × 8 grid, phosphor traces, trigger marker, readouts, settings.

use auralis_dsp::level::to_db;
use auralis_dsp::scope::Trigger;
use eframe::egui::{self, Align2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::engine::{SCOPE_DIVISIONS_X, SCOPE_DIVISIONS_Y, SCOPE_POINTS, ScopeSettings, Snapshot};
use crate::render::scope::{self as renderer, Style, Trace};
use crate::theme::{self, ANALYSIS_BG, GRID, PEAK, SIGNAL, TEXT, TEXT_MUTED, TEXT_SECONDARY, fr};
use crate::widgets::segmented;

/// Persistence buffer key of the oscilloscope screen.
const SCOPE_ID: u64 = 1;
const MAX_AUTO_GAIN: f32 = 1000.0;

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Display {
    #[default]
    Overlay,
    Split,
    Xy,
}

/// UI-only oscilloscope state.
pub struct ScopeView {
    pub display: Display,
    /// 0..0.98: fraction of the previous image kept per 1/60 s.
    pub persistence: f32,
    pub auto_gain: bool,
    gain: f32,
    left: Vec<[f32; 2]>,
    right: Vec<[f32; 2]>,
}

impl Default for ScopeView {
    fn default() -> Self {
        Self {
            display: Display::Overlay,
            persistence: 0.6,
            auto_gain: true,
            gain: 1.0,
            left: Vec::with_capacity(SCOPE_POINTS),
            right: Vec::with_capacity(SCOPE_POINTS),
        }
    }
}

pub fn screen(ui: &mut Ui, snap: &Snapshot, settings: &ScopeSettings, view: &mut ScopeView) {
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    // Auto gain: rise at once, relax over ~1 s, so the trace fills about 90 % of the height.
    let peak = snap
        .scope
        .iter()
        .flatten()
        .fold(0f32, |m, s| m.max(s.abs()));
    let target = if view.auto_gain && peak > 1e-4 {
        (0.9 / peak).clamp(1.0, MAX_AUTO_GAIN)
    } else {
        1.0
    };
    view.gain = if target < view.gain {
        target
    } else {
        view.gain + (target - view.gain) * (dt / 1.0).min(1.0)
    };

    theme::panel().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            theme::panel_title(ui, "Oscilloscope");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let trigger = match (settings.trigger, snap.scope_triggered) {
                    (Trigger::Free, _) => ("Libre", TEXT_MUTED),
                    (_, true) => ("Déclenché", SIGNAL),
                    (_, false) => ("En attente de déclenchement", PEAK),
                };
                ui.label(RichText::new(trigger.0).size(11.0).color(trigger.1));
            });
        });
        let readout_h = 44.0;
        let size = vec2(
            ui.available_width(),
            (ui.available_height() - readout_h).max(200.0),
        );
        plot(ui, size, snap, settings, view, dt);
        readouts(ui, snap);
    });
}

fn plot(
    ui: &mut Ui,
    size: egui::Vec2,
    snap: &Snapshot,
    settings: &ScopeSettings,
    view: &mut ScopeView,
    dt: f32,
) {
    let (outer, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(outer);
    let xy = view.display == Display::Xy;
    // X-Y keeps a square plot; time views use the 10 × 8 grid.
    let plot = if xy {
        let side = outer.width().min(outer.height() - 8.0);
        Rect::from_center_size(outer.center(), vec2(side, side))
    } else {
        Rect::from_min_max(outer.min + vec2(4.0, 4.0), outer.max - vec2(30.0, 22.0))
    };
    painter.rect_filled(plot, 6, ANALYSIS_BG);

    let (cols, rows) = if xy {
        (8.0, 8.0)
    } else {
        (SCOPE_DIVISIONS_X, SCOPE_DIVISIONS_Y)
    };
    for i in 0..=cols as usize {
        let x = plot.left() + plot.width() * i as f32 / cols;
        let strong = i as f32 == cols / 2.0;
        painter.vline(x, plot.y_range(), grid_stroke(strong));
    }
    for j in 0..=rows as usize {
        let y = plot.top() + plot.height() * j as f32 / rows;
        let strong = j as f32 == rows / 2.0 || (view.display == Display::Split && j % 4 == 2);
        painter.hline(plot.x_range(), y, grid_stroke(strong));
    }

    let g = view.gain;
    view.left.clear();
    view.right.clear();
    let n = SCOPE_POINTS as f32 - 1.0;
    let [l, r] = &snap.scope;
    match view.display {
        Display::Overlay | Display::Split => {
            let (off, scale) = if view.display == Display::Split {
                (0.5, 0.5)
            } else {
                (0.0, 1.0)
            };
            for (i, (a, b)) in l.iter().zip(r).enumerate() {
                let x = -1.0 + 2.0 * i as f32 / n;
                view.left.push([x, off + a * g * scale]);
                view.right.push([x, -off + b * g * scale]);
            }
        }
        Display::Xy => {
            view.left
                .extend(l.iter().zip(r).map(|(a, b)| [a * g, b * g]));
        }
    }
    let mut traces = vec![Trace {
        points: &view.left,
        color: SIGNAL,
        style: Style::Line,
    }];
    if !xy {
        traces.push(Trace {
            points: &view.right,
            color: PEAK,
            style: Style::Line,
        });
    }
    renderer::paint(&painter, plot, SCOPE_ID, &traces, view.persistence, dt);

    let font = theme::mono(10.0);
    if xy {
        painter.text(
            plot.right_center() + vec2(4.0, 0.0),
            Align2::LEFT_CENTER,
            "L",
            font.clone(),
            SIGNAL,
        );
        painter.text(
            plot.center_top() - vec2(0.0, 2.0),
            Align2::CENTER_BOTTOM,
            "R",
            font,
            PEAK,
        );
        return;
    }

    // Trigger level: dashed line with a "T" tag on the right edge (L trace scale).
    if settings.trigger != Trigger::Free {
        let (off, scale) = if view.display == Display::Split {
            (0.5, 0.5)
        } else {
            (0.0, 1.0)
        };
        let y_norm = off + settings.level * g * scale;
        if (-1.0..=1.0).contains(&y_norm) {
            let y = plot.center().y - y_norm * plot.height() / 2.0;
            painter.extend(egui::Shape::dashed_line(
                &[pos2(plot.left(), y), pos2(plot.right(), y)],
                Stroke::new(1.0, TEXT_MUTED),
                6.0,
                4.0,
            ));
            let tag = Rect::from_min_size(pos2(plot.right() + 4.0, y - 8.0), vec2(16.0, 16.0));
            painter.rect_filled(tag, 3, TEXT_MUTED);
            painter.text(
                tag.center(),
                Align2::CENTER_CENTER,
                "T",
                theme::mono(11.0),
                ANALYSIS_BG,
            );
        }
    }

    painter.text(
        plot.left_bottom() + vec2(0.0, 4.0),
        Align2::LEFT_TOP,
        format!("{} ms/div", fr(f64::from(settings.ms_per_div), 1)),
        font.clone(),
        TEXT_SECONDARY,
    );
    let gain_db = 20.0 * g.log10();
    painter.text(
        plot.right_bottom() + vec2(0.0, 4.0),
        Align2::RIGHT_TOP,
        format!("gain +{} dB", fr(f64::from(gain_db), 1)),
        font,
        TEXT_SECONDARY,
    );
}

fn grid_stroke(strong: bool) -> Stroke {
    if strong {
        Stroke::new(1.0, GRID.gamma_multiply(1.8))
    } else {
        Stroke::new(1.0, GRID)
    }
}

fn readouts(ui: &mut Ui, snap: &Snapshot) {
    let freq = snap.pitch.map(|p| p.freq_hz);
    let value = |text: String| RichText::new(text).font(theme::mono(13.0)).color(TEXT);
    let label = |text: &str| RichText::new(text).size(11.0).color(TEXT_MUTED);
    let pp = |c: usize| {
        let v = snap.scope_stats[c].peak_to_peak;
        if v > 1e-6 {
            fr(f64::from(to_db(v)), 1)
        } else {
            "−∞".to_owned()
        }
    };
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(label("Fréquence"));
        ui.label(value(freq.map_or("—".to_owned(), |f| {
            format!("{} Hz", fr(f64::from(f), 1))
        })));
        ui.add_space(14.0);
        ui.label(label("Période"));
        ui.label(value(freq.map_or("—".to_owned(), |f| {
            format!("{} ms", fr(f64::from(1000.0 / f), 2))
        })));
        ui.add_space(14.0);
        ui.label(label("Crête à crête"));
        ui.label(value(format!("L {} · R {} dBFS", pp(0), pp(1))));
        ui.add_space(14.0);
        ui.label(label("Offset DC"));
        ui.label(value(format!(
            "L {} · R {}",
            fr(f64::from(snap.scope_stats[0].dc), 3),
            fr(f64::from(snap.scope_stats[1].dc), 3)
        )));
    });
}

/// Returns true when the engine-side settings changed.
pub fn settings_ui(ui: &mut Ui, settings: &mut ScopeSettings, view: &mut ScopeView) -> bool {
    let mut changed = false;
    label(ui, "Déclenchement");
    changed |= segmented(
        ui,
        &mut settings.trigger,
        &[
            (Trigger::Note, "Note"),
            (Trigger::RisingEdge, "Front montant"),
            (Trigger::Free, "Libre"),
        ],
    );
    label(ui, "Affichage");
    segmented(
        ui,
        &mut view.display,
        &[
            (Display::Overlay, "Superposé"),
            (Display::Split, "Séparé"),
            (Display::Xy, "X-Y"),
        ],
    );
    label(ui, "Base de temps");
    changed |= ui
        .add(
            egui::Slider::new(&mut settings.ms_per_div, 0.5..=10.0)
                .logarithmic(true)
                .custom_formatter(|v, _| fr(v, 1))
                .suffix(" ms/div"),
        )
        .changed();
    label(ui, "Niveau de déclenchement");
    changed |= ui
        .add(
            egui::Slider::new(&mut settings.level, -1.0..=1.0)
                .step_by(0.01)
                .custom_formatter(|v, _| fr(v, 2)),
        )
        .changed();
    label(ui, "Persistance");
    ui.add(
        egui::Slider::new(&mut view.persistence, 0.0..=0.98)
            .custom_formatter(|v, _| format!("{} %", fr(v * 100.0, 0))),
    );
    ui.add_space(6.0);
    ui.checkbox(&mut view.auto_gain, "Gain automatique");
    changed
}

fn label(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).color(TEXT_MUTED));
}
