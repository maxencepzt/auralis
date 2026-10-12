//! Spectrogram screen: axes, color legend and settings around the wgpu renderer.

use auralis_dsp::notes::{self, Notation};
use auralis_dsp::spectrogram::{ColumnMapper, FreqScale};
use eframe::egui::{self, Align2, Mesh, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::engine::{F_MAX, F_MIN, SPECTROGRAM_CAPACITY, SPECTROGRAM_ROWS, Snapshot};
use crate::render::spectrogram::{self as renderer, Palette};
use crate::theme::{self, ANALYSIS_BG, BORDER, TEXT_MUTED, TEXT_SECONDARY, fr};
use crate::widgets::segmented;

const HZ_TICKS: [f32; 9] = [
    50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0, 20_000.0,
];

/// UI-only spectrogram settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpectrogramView {
    pub palette: Palette,
    pub seconds: f32,
    pub range_db: f32,
    pub vertical: bool,
}

impl Default for SpectrogramView {
    fn default() -> Self {
        Self {
            palette: Palette::Ice,
            seconds: 12.0,
            range_db: 96.0,
            vertical: false,
        }
    }
}

/// Row ↔ frequency mapping for the axis labels, matching the engine's mapper.
pub fn axis_mapper(scale: FreqScale) -> ColumnMapper {
    let f_min = if scale == FreqScale::Linear {
        0.0
    } else {
        F_MIN
    };
    // Bin layout does not matter for label positions.
    ColumnMapper::new(scale, SPECTROGRAM_ROWS, f_min, F_MAX, 1.0, 2)
}

/// Spectrogram with frequency axis (Hz + notes), time axis and color legend.
#[allow(clippy::too_many_arguments)]
pub fn plot(
    ui: &mut Ui,
    size: egui::Vec2,
    snap: &Snapshot,
    view: &SpectrogramView,
    seconds: f32,
    mapper: &ColumnMapper,
    notation: Notation,
    legend: bool,
) {
    let (outer, _) = ui.allocate_exact_size(size, Sense::hover());
    let legend_w = if legend { 46.0 } else { 0.0 };
    let (left, bottom) = if view.vertical {
        (34.0, 30.0)
    } else {
        (40.0, 18.0)
    };
    let plot = Rect::from_min_max(
        outer.min + vec2(left, 4.0),
        outer.max - vec2(30.0 + legend_w, bottom),
    );
    let painter = ui.painter_at(outer);
    painter.rect_filled(plot, 6, ANALYSIS_BG);

    let visible = (seconds * snap.columns_per_s)
        .round()
        .clamp(1.0, SPECTROGRAM_CAPACITY as f32);
    renderer::paint(
        &painter,
        plot,
        &renderer::View {
            visible_columns: visible as u32,
            db_floor: -view.range_db,
            db_ceiling: 0.0,
            palette: view.palette,
            vertical: view.vertical,
        },
    );

    // Frequency axis: position along the frequency direction, 0..1 from low to high.
    let rows = SPECTROGRAM_ROWS as f32;
    let freq_pos = |f: f32| (mapper.row_of_freq(f) + 0.5) / rows;
    let font = theme::mono(10.0);
    // Labels closer than this along the frequency axis are skipped (Mel/Linear crowd the lows).
    let (axis_len, min_gap) = if view.vertical {
        (plot.width(), 34.0)
    } else {
        (plot.height(), 14.0)
    };
    let mut last = f32::NEG_INFINITY;
    for f in HZ_TICKS {
        let t = freq_pos(f);
        if !(0.0..=1.0).contains(&t) || t * axis_len - last < min_gap {
            continue;
        }
        last = t * axis_len;
        let label = if f >= 1000.0 {
            format!("{}k", fr(f64::from(f / 1000.0), 0))
        } else {
            fr(f64::from(f), 0)
        };
        if view.vertical {
            let x = plot.left() + t * plot.width();
            painter.text(
                pos2(x, plot.bottom() + 3.0),
                Align2::CENTER_TOP,
                label,
                font.clone(),
                TEXT_MUTED,
            );
        } else {
            let y = plot.bottom() - t * plot.height();
            painter.text(
                pos2(plot.left() - 5.0, y),
                Align2::RIGHT_CENTER,
                label,
                font.clone(),
                TEXT_MUTED,
            );
        }
    }
    last = f32::NEG_INFINITY;
    for octave in 1..=8 {
        let midi = 12 * (octave + 1);
        let t = freq_pos(notes::midi_to_hz(midi as f32, 440.0));
        if !(0.0..=1.0).contains(&t) || t * axis_len - last < min_gap {
            continue;
        }
        last = t * axis_len;
        let name = notes::note_name(midi, notation);
        if view.vertical {
            let x = plot.left() + t * plot.width();
            painter.text(
                pos2(x, plot.bottom() + 16.0),
                Align2::CENTER_TOP,
                name,
                font.clone(),
                TEXT_SECONDARY,
            );
        } else {
            let y = plot.bottom() - t * plot.height();
            painter.hline(
                (plot.right() - 4.0)..=plot.right(),
                y,
                Stroke::new(1.0, TEXT_MUTED),
            );
            painter.text(
                pos2(plot.right() + 4.0, y),
                Align2::LEFT_CENTER,
                name,
                font.clone(),
                TEXT_SECONDARY,
            );
        }
    }

    // Time axis: 0 s at the newest edge.
    let step = if seconds > 30.0 {
        10.0
    } else if seconds > 10.0 {
        2.0
    } else {
        1.0
    };
    let mut s = 0.0;
    while s <= seconds + 0.01 {
        let t = s / seconds;
        let label = if s == 0.0 {
            "0 s".to_owned()
        } else {
            format!("\u{2212}{} s", fr(f64::from(s), 0))
        };
        if view.vertical {
            let y = plot.top() + t * plot.height();
            painter.text(
                pos2(plot.left() - 5.0, y),
                Align2::RIGHT_CENTER,
                label,
                font.clone(),
                TEXT_MUTED,
            );
        } else {
            let x = plot.right() - t * plot.width();
            painter.text(
                pos2(x, plot.bottom() + 3.0),
                Align2::CENTER_TOP,
                label,
                font.clone(),
                TEXT_MUTED,
            );
        }
        s += step;
    }

    if legend {
        let bar = Rect::from_min_size(
            pos2(outer.right() - legend_w + 10.0, plot.top() + 8.0),
            vec2(10.0, plot.height() - 16.0),
        );
        gradient(&painter, bar, view.palette, true);
        painter.rect_stroke(bar, 2, Stroke::new(1.0, BORDER), egui::StrokeKind::Outside);
        for (t, db) in [
            (0.0, 0.0),
            (0.5, -view.range_db / 2.0),
            (1.0, -view.range_db),
        ] {
            painter.text(
                pos2(bar.right() + 4.0, bar.top() + t * bar.height()),
                Align2::LEFT_CENTER,
                fr(f64::from(db), 0),
                font.clone(),
                TEXT_MUTED,
            );
        }
    }
}

/// Palette stops as a gradient (top = strongest when `vertical`).
fn gradient(painter: &egui::Painter, rect: Rect, palette: Palette, vertical: bool) {
    let stops = palette.stops();
    let mut mesh = Mesh::default();
    for (i, c) in stops.iter().enumerate() {
        let t = i as f32 / (stops.len() - 1) as f32;
        if vertical {
            let y = rect.bottom() - t * rect.height();
            mesh.colored_vertex(pos2(rect.left(), y), *c);
            mesh.colored_vertex(pos2(rect.right(), y), *c);
        } else {
            let x = rect.left() + t * rect.width();
            mesh.colored_vertex(pos2(x, rect.bottom()), *c);
            mesh.colored_vertex(pos2(x, rect.top()), *c);
        }
        if i > 0 {
            let k = 2 * i as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k + 1, k);
        }
    }
    painter.add(mesh);
}

fn palette_button(ui: &mut Ui, palette: Palette, name: &str, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(80.0, 44.0), Sense::click());
    let painter = ui.painter_at(rect);
    let stroke = if selected {
        Stroke::new(1.5, theme::SIGNAL)
    } else if response.hovered() {
        Stroke::new(1.0, TEXT_MUTED)
    } else {
        Stroke::new(1.0, BORDER)
    };
    painter.rect(rect, 6, theme::PANEL_BG, stroke, egui::StrokeKind::Inside);
    let strip = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(rect.width() - 16.0, 10.0));
    gradient(&painter, strip, palette, false);
    painter.text(
        pos2(rect.center().x, rect.bottom() - 8.0),
        Align2::CENTER_BOTTOM,
        name,
        egui::FontId::proportional(12.0),
        if selected {
            theme::TEXT
        } else {
            TEXT_SECONDARY
        },
    );
    response.clicked()
}

/// Returns true when the engine-side scale changed.
pub fn settings_ui(ui: &mut Ui, view: &mut SpectrogramView, scale: &mut FreqScale) -> bool {
    label(ui, "Palette");
    ui.horizontal(|ui| {
        for (p, name) in [
            (Palette::Ice, "Glace"),
            (Palette::Magma, "Magma"),
            (Palette::Gray, "Gris"),
        ] {
            if palette_button(ui, p, name, view.palette == p) {
                view.palette = p;
            }
        }
    });

    label(ui, "Échelle");
    let scale_changed = segmented(
        ui,
        scale,
        &[
            (FreqScale::Log, "Log"),
            (FreqScale::Mel, "Mel"),
            (FreqScale::Linear, "Linéaire"),
        ],
    );

    label(ui, "Durée");
    ui.add(
        egui::Slider::new(&mut view.seconds, 2.0..=60.0)
            .step_by(1.0)
            .custom_formatter(|v, _| fr(v, 0))
            .suffix(" s"),
    );

    label(ui, "Plage dynamique");
    ui.add(
        egui::Slider::new(&mut view.range_db, 48.0..=144.0)
            .step_by(6.0)
            .custom_formatter(|v, _| fr(v, 0))
            .suffix(" dB"),
    );

    label(ui, "Défilement");
    segmented(
        ui,
        &mut view.vertical,
        &[(false, "Horizontal"), (true, "Vertical")],
    );
    scale_changed
}

fn label(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).color(TEXT_MUTED));
}
