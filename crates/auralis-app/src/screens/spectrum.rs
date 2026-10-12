//! Spectrum screen: log-frequency plot, hover readout, settings.

use auralis_dsp::notes::{self, Notation};
use auralis_dsp::window::WindowKind;
use eframe::egui::{self, Align2, Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::engine::{AnalysisSettings, ChannelMode, F_MAX, F_MIN, SPECTRUM_POINTS, Snapshot};
use crate::render;
use crate::theme::{
    self, ALERT, ANALYSIS_BG, GRID, PEAK, SIGNAL, TEXT, TEXT_MUTED, TEXT_SECONDARY, fr,
};
use crate::widgets::segmented;

pub const DB_TOP: f32 = 0.0;
pub const DB_BOTTOM: f32 = -96.0;
/// Below this YIN clarity the fundamental tag is hidden (noise, chords).
const PITCH_LABEL_CLARITY: f32 = 0.8;
/// Masking zones: both curves above this level and within `MASK_DB` of each other.
const MASK_FLOOR_DB: f32 = -60.0;
const MASK_DB: f32 = 6.0;
const MASK_MIN_POINTS: usize = 3;
const KEYBOARD_HEIGHT: f32 = 12.0;
const MAJOR_FREQS: [f32; 10] = [
    20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0, 20_000.0,
];

/// UI-only state of the spectrum display.
pub struct SpectrumView {
    pub note_markers: bool,
    /// H1..H16 markers of the detected fundamental.
    pub harmonics: bool,
    /// Piano keyboard under the frequency axis, detected note highlighted.
    pub keyboard: bool,
    /// La4 reference for note names (follows the tuner setting).
    pub a4_hz: f32,
    /// Frozen reference curve "B".
    pub reference: Option<Box<[f32; SPECTRUM_POINTS]>>,
}

impl Default for SpectrumView {
    fn default() -> Self {
        Self {
            note_markers: true,
            harmonics: true,
            keyboard: true,
            a4_hz: 440.0,
            reference: None,
        }
    }
}

/// What the settings panel asks the app to do.
#[derive(Default)]
pub struct SettingsActions {
    pub settings_changed: bool,
    pub reset_peaks: bool,
    /// The comparison input ("Entrée 2") selection changed.
    pub compare_changed: bool,
}

fn axis_t(f: f32) -> f32 {
    (f / F_MIN).ln() / (F_MAX / F_MIN).ln()
}

pub fn freq_to_x(rect: Rect, f: f32) -> f32 {
    rect.left() + rect.width() * axis_t(f)
}

fn x_to_freq(rect: Rect, x: f32) -> f32 {
    F_MIN * (F_MAX / F_MIN).powf((x - rect.left()) / rect.width())
}

fn db_to_y(rect: Rect, db: f32) -> f32 {
    let t = ((db - DB_TOP) / (DB_BOTTOM - DB_TOP)).clamp(0.0, 1.0);
    rect.top() + t * rect.height()
}

/// Curve value at `f`, linearly interpolated between display points.
fn curve_at(curve: &[f32], f: f32) -> f32 {
    let pos = axis_t(f).clamp(0.0, 1.0) * (curve.len() - 1) as f32;
    let i = (pos as usize).min(curve.len() - 2);
    let frac = pos - i as f32;
    curve[i] + (curve[i + 1] - curve[i]) * frac
}

fn freq_label(f: f32) -> String {
    if f >= 1000.0 {
        format!("{}k", fr(f64::from(f / 1000.0), 0))
    } else {
        fr(f64::from(f), 0)
    }
}

fn hz_text(f: f32) -> String {
    let decimals = if f < 100.0 { 1 } else { 0 };
    format!("{} Hz", fr(f64::from(f), decimals))
}

fn note_text_at(f: f32, notation: Notation, a4_hz: f32) -> String {
    let n = notes::nearest_note(f, a4_hz);
    let cents = n.cents.round() as i32;
    let sign = if cents > 0 {
        "+"
    } else if cents < 0 {
        "\u{2212}"
    } else {
        "±"
    };
    format!(
        "{} {sign}{} c",
        notes::note_name(n.midi, notation),
        cents.abs()
    )
}

/// Full spectrum plot with axes, curves, note markers, fundamental tag and hover readout.
pub fn plot(
    ui: &mut Ui,
    size: egui::Vec2,
    snap: &Snapshot,
    settings: &AnalysisSettings,
    view: &SpectrumView,
    notation: Notation,
) {
    let (outer, response) = ui.allocate_exact_size(size, Sense::hover());
    // Frequency labels, then the keyboard, then the octave names under it.
    let keyboard_space = if view.keyboard {
        KEYBOARD_HEIGHT + 4.0
    } else {
        0.0
    };
    let bottom_margin = 20.0 + keyboard_space + if view.note_markers { 18.0 } else { 0.0 };
    let plot = Rect::from_min_max(
        outer.min + vec2(34.0, 4.0),
        outer.max - vec2(14.0, bottom_margin),
    );
    let painter = ui.painter_at(outer);
    painter.rect_filled(plot, 6, ANALYSIS_BG);

    // Grid: decade multiples (minor) and labelled majors.
    let minor = Stroke::new(1.0, GRID.gamma_multiply(0.55));
    let mut decade = 10.0;
    while decade < F_MAX {
        for k in 1..10 {
            let f = decade * k as f32;
            if (F_MIN..=F_MAX).contains(&f) {
                painter.vline(freq_to_x(plot, f), plot.y_range(), minor);
            }
        }
        decade *= 10.0;
    }
    for f in MAJOR_FREQS {
        let x = freq_to_x(plot, f);
        painter.vline(x, plot.y_range(), Stroke::new(1.0, GRID));
        painter.text(
            pos2(x, plot.bottom() + 3.0),
            Align2::CENTER_TOP,
            freq_label(f),
            theme::mono(10.0),
            TEXT_MUTED,
        );
    }
    let mut db = DB_TOP;
    while db >= DB_BOTTOM {
        let y = db_to_y(plot, db);
        painter.hline(plot.x_range(), y, Stroke::new(1.0, GRID));
        painter.text(
            pos2(plot.left() - 5.0, y),
            Align2::RIGHT_CENTER,
            fr(f64::from(db), 0),
            theme::mono(10.0),
            TEXT_MUTED,
        );
        db -= 12.0;
    }

    let compare = snap.compare_active.then_some(&snap.spectrum_compare[..]);
    let legend_left = if let Some(compare) = compare {
        let x = |i: f32| {
            let t = i / (SPECTRUM_POINTS - 1) as f32;
            (plot.left() + t * plot.width()).clamp(plot.left(), plot.right())
        };
        for (start, end) in masking_runs(&snap.spectrum, compare) {
            let band =
                Rect::from_x_y_ranges(x(start as f32 - 0.5)..=x(end as f32 + 0.5), plot.y_range());
            painter.rect_filled(band, 0, ALERT.gamma_multiply(0.07));
            painter.rect_filled(
                band.with_min_y(plot.bottom() - 3.0),
                0,
                ALERT.gamma_multiply(0.7),
            );
        }
        plot_legend(
            &painter,
            plot,
            &[(PEAK, "Entrée 2", false), (ALERT, "Masquage", true)],
        )
    } else {
        plot.right()
    };

    let f0 = snap
        .pitch
        .filter(|p| p.clarity >= PITCH_LABEL_CLARITY)
        .map(|p| p.freq_hz)
        .filter(|f| (F_MIN..F_MAX).contains(f));
    if let Some(f0) = f0.filter(|_| view.harmonics) {
        harmonic_markers(&painter, plot, f0, legend_left);
    }

    render::spectrum::paint(
        &painter,
        plot,
        &render::spectrum::Curves {
            live: &snap.spectrum,
            peak: settings.peak_hold.then_some(&snap.spectrum_peak[..]),
            reference: view.reference.as_deref().map(|r| &r[..]),
            compare,
            db_top: DB_TOP,
            db_bottom: DB_BOTTOM,
        },
    );

    let hover = response.hover_pos().filter(|p| plot.contains(*p));
    if view.keyboard {
        let midi = |f: f32| notes::nearest_note(f, view.a4_hz).midi;
        keyboard(
            &painter,
            plot,
            plot.bottom() + 18.0,
            view.a4_hz,
            f0.map(midi),
            hover.map(|p| midi(x_to_freq(plot, p.x))),
        );
    }

    if view.note_markers {
        let y = plot.bottom() + 20.0 + keyboard_space;
        for octave in 1..=8 {
            let f = notes::midi_to_hz((12 * (octave + 1)) as f32, view.a4_hz);
            let x = freq_to_x(plot, f);
            painter.vline(
                x,
                (plot.bottom() - 6.0)..=plot.bottom(),
                Stroke::new(1.0, TEXT_MUTED),
            );
            painter.text(
                pos2(x, y),
                Align2::CENTER_TOP,
                notes::note_name(12 * (octave + 1), notation),
                theme::mono(10.0),
                TEXT_SECONDARY,
            );
        }
    }

    if let Some(f0) = f0 {
        let x = freq_to_x(plot, f0);
        let y = db_to_y(plot, curve_at(&snap.spectrum, f0));
        painter.circle_filled(pos2(x, y), 3.0, SIGNAL);
        let n = notes::nearest_note(f0, view.a4_hz);
        let text = format!("{} · {}", notes::note_name(n.midi, notation), hz_text(f0));
        tag(
            &painter,
            pos2(x, (y - 12.0).max(plot.top() + 12.0)),
            &text,
            SIGNAL,
            plot,
        );
    }

    if let Some(pos) = hover {
        let f = x_to_freq(plot, pos.x);
        let level = curve_at(&snap.spectrum, f);
        let y = db_to_y(plot, level);
        let cursor = Stroke::new(1.0, TEXT_MUTED.gamma_multiply(0.6));
        painter.vline(pos.x, plot.y_range(), cursor);
        painter.hline(plot.x_range(), y, cursor);
        painter.circle_stroke(pos2(pos.x, y), 4.0, Stroke::new(1.5, TEXT));
        let text = format!(
            "{}   {} dB   {}",
            hz_text(f),
            fr(f64::from(level), 1),
            note_text_at(f, notation, view.a4_hz)
        );
        tag(&painter, pos2(pos.x, pos.y - 16.0), &text, TEXT, plot);
    }
}

/// Index ranges (inclusive) where both curves are loud and close: one may mask the other.
/// Runs less than `MASK_MIN_POINTS` apart are merged and shorter ones dropped (noise).
fn masking_runs(a: &[f32], b: &[f32]) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, (&a, &b)) in a.iter().zip(b).enumerate() {
        if a > MASK_FLOOR_DB && b > MASK_FLOOR_DB && (a - b).abs() <= MASK_DB {
            match runs.last_mut() {
                Some(run) if i - run.1 <= MASK_MIN_POINTS => run.1 = i,
                _ => runs.push((i, i)),
            }
        }
    }
    runs.retain(|&(start, end)| end - start + 1 >= MASK_MIN_POINTS);
    runs
}

/// Faint lines at H2..H16 of `f0`; "Hk" labels where they fit left of `label_limit`.
fn harmonic_markers(painter: &egui::Painter, plot: Rect, f0: f32, label_limit: f32) {
    let line = Stroke::new(1.0, TEXT_MUTED.gamma_multiply(0.22));
    let mut labels_right = plot.left();
    for k in 2..=16 {
        let f = k as f32 * f0;
        if f > F_MAX {
            break;
        }
        let x = freq_to_x(plot, f);
        let galley = painter.layout_no_wrap(format!("H{k}"), theme::mono(9.0), TEXT_MUTED);
        let half = galley.size().x / 2.0;
        let mut top = plot.top();
        if x - half > labels_right + 4.0 && x + half < label_limit - 6.0 {
            painter.galley(pos2(x - half, plot.top() + 3.0), galley, TEXT_MUTED);
            labels_right = x + half;
            top += 15.0;
        }
        painter.vline(x, top..=plot.bottom(), line);
    }
}

fn is_black_key(midi: i32) -> bool {
    matches!(midi.rem_euclid(12), 1 | 3 | 6 | 8 | 10)
}

/// Piano strip at `top`, keys on the plot's log-frequency axis; detected key in `SIGNAL`.
fn keyboard(
    painter: &egui::Painter,
    plot: Rect,
    top: f32,
    a4_hz: f32,
    detected: Option<i32>,
    hovered: Option<i32>,
) {
    let strip = Rect::from_x_y_ranges(plot.x_range(), top..=top + KEYBOARD_HEIGHT);
    let painter = painter.with_clip_rect(strip.intersect(painter.clip_rect()));
    let x = |midi: f32| freq_to_x(plot, notes::midi_to_hz(midi, a4_hz));
    // Too narrow for real keys: plain semitone slots, octaves marked at each C.
    let detailed = x(1.0) - x(0.0) >= 3.0;
    let black = |m: i32| detailed && is_black_key(m);
    let gap = Stroke::new(1.0, ANALYSIS_BG);
    let color = |m: i32, base: Color32| {
        if Some(m) == detected {
            SIGNAL
        } else if Some(m) == hovered {
            // One step lighter than the key itself.
            TEXT_MUTED.gamma_multiply(if black(m) { 0.45 } else { 0.85 })
        } else {
            base
        }
    };
    painter.rect_filled(strip, 2, TEXT_MUTED.gamma_multiply(0.55));

    let first = notes::nearest_note(F_MIN, a4_hz).midi - 1;
    let last = notes::nearest_note(F_MAX, a4_hz).midi + 1;
    for m in [hovered, detected].into_iter().flatten() {
        if !black(m) {
            // A white key reaches the middle of its black neighbors.
            let left = if black(m - 1) { -1.0 } else { -0.5 };
            let right = if black(m + 1) { 1.0 } else { 0.5 };
            let span = x(m as f32 + left)..=x(m as f32 + right);
            painter.rect_filled(
                Rect::from_x_y_ranges(span, strip.y_range()),
                1,
                color(m, SIGNAL),
            );
        }
    }
    for m in first..=last {
        let mf = m as f32;
        if black(m) {
            painter.vline(x(mf), strip.y_range(), gap);
            let key =
                Rect::from_x_y_ranges(x(mf - 0.5)..=x(mf + 0.5), top..=top + KEYBOARD_HEIGHT * 0.6);
            painter.rect_filled(key, 1, color(m, ANALYSIS_BG));
        } else if detailed && !black(m + 1) || !detailed && m.rem_euclid(12) == 11 {
            painter.vline(x(mf + 0.5), strip.y_range(), gap);
        }
    }
}

/// Swatches right-aligned at the top of the plot (`band`: filled box instead of a line);
/// returns their left edge.
fn plot_legend(painter: &egui::Painter, plot: Rect, items: &[(Color32, &str, bool)]) -> f32 {
    let y = plot.top() + 10.0;
    let mut x = plot.right() - 8.0;
    for &(color, text, band) in items.iter().rev() {
        let font = egui::FontId::proportional(11.0);
        let galley = painter.layout_no_wrap(text.to_owned(), font, TEXT_SECONDARY);
        x -= galley.size().x;
        painter.galley(pos2(x, y - galley.size().y / 2.0), galley, TEXT_SECONDARY);
        x -= 18.0;
        let swatch = Rect::from_min_max(pos2(x, y - 4.0), pos2(x + 14.0, y + 4.0));
        if band {
            painter.rect_filled(swatch, 2, color.gamma_multiply(0.35));
        } else {
            painter.hline(swatch.x_range(), y, Stroke::new(1.5, color));
        }
        x -= 12.0;
    }
    x
}

/// Small rounded label centered above `anchor`, kept inside `bounds`.
fn tag(painter: &egui::Painter, anchor: Pos2, text: &str, color: Color32, bounds: Rect) {
    let galley = painter.layout_no_wrap(text.to_owned(), theme::mono(11.0), color);
    let size = galley.size() + vec2(14.0, 6.0);
    let mut rect = Rect::from_center_size(anchor, size);
    rect = rect.translate(vec2(
        (bounds.left() + 2.0 - rect.left()).max(0.0)
            + (bounds.right() - 2.0 - rect.right()).min(0.0),
        (bounds.top() + 2.0 - rect.top()).max(0.0),
    ));
    painter.rect(
        rect,
        6,
        theme::PANEL_BG,
        Stroke::new(1.0, color.gamma_multiply(0.5)),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.center() - galley.size() / 2.0, galley, color);
}

/// `pairs`: channel pairs of the current input; `compare`: pair shown as "Entrée 2", if any.
pub fn settings_ui(
    ui: &mut Ui,
    settings: &mut AnalysisSettings,
    view: &mut SpectrumView,
    snap: &Snapshot,
    pairs: &[(u16, u16)],
    compare: &mut Option<(u16, u16)>,
) -> SettingsActions {
    let mut actions = SettingsActions::default();
    let mut changed = false;

    label(ui, "Taille FFT");
    // `None` is the multi-resolution mode.
    let mut size = (!settings.multi_resolution).then_some(settings.fft_size);
    if segmented(
        ui,
        &mut size,
        &[
            (None, "Multi"),
            (Some(2048), "2048"),
            (Some(4096), "4096"),
            (Some(8192), "8192"),
            (Some(16_384), "16384"),
        ],
    ) {
        changed = true;
        settings.multi_resolution = size.is_none();
        if let Some(size) = size {
            settings.fft_size = size;
        }
    }
    let text = if settings.multi_resolution {
        "16384 / 4096 / 1024 points\nselon la bande".to_owned()
    } else {
        let rate = snap.sample_rate as f32;
        let resolution = rate / settings.fft_size as f32;
        let window_ms = settings.fft_size as f32 / rate * 1000.0;
        format!(
            "Résolution {} Hz · fenêtre {} ms",
            fr(f64::from(resolution), 1),
            fr(f64::from(window_ms), 0)
        )
    };
    ui.label(
        RichText::new(text)
            .font(theme::mono(11.0))
            .color(TEXT_MUTED),
    );

    label(ui, "Fenêtre");
    changed |= segmented(
        ui,
        &mut settings.window,
        &[
            (WindowKind::Hann, "Hann"),
            (WindowKind::BlackmanHarris, "Blackman-Harris"),
            (WindowKind::FlatTop, "Flat-top"),
        ],
    );

    label(ui, "Lissage (octave)");
    changed |= segmented(
        ui,
        &mut settings.smoothing,
        &[
            (None, "Aucun"),
            (Some(3.0), "1/3"),
            (Some(6.0), "1/6"),
            (Some(12.0), "1/12"),
            (Some(24.0), "1/24"),
        ],
    );

    label(ui, "Pente (dB/oct)");
    changed |= segmented(
        ui,
        &mut settings.slope_db_per_oct,
        &[(0.0, "0"), (3.0, "3"), (4.5, "4,5")],
    );

    label(ui, "Canal");
    changed |= segmented(
        ui,
        &mut settings.channel,
        &[
            (ChannelMode::Sum, "L+R"),
            (ChannelMode::Left, "L"),
            (ChannelMode::Right, "R"),
            (ChannelMode::Mid, "Mid"),
            (ChannelMode::Side, "Side"),
        ],
    );

    label(ui, "Comparaison");
    let selected = compare.map_or_else(|| "Aucune".to_owned(), pair_label);
    egui::ComboBox::from_id_salt("spectrum_compare")
        .selected_text(selected)
        .width(140.0)
        .show_ui(ui, |ui| {
            for option in std::iter::once(None).chain(pairs.iter().copied().map(Some)) {
                let text = option.map_or_else(|| "Aucune".to_owned(), pair_label);
                if ui.selectable_label(*compare == option, text).clicked() && *compare != option {
                    *compare = option;
                    actions.compare_changed = true;
                }
            }
        });

    label(ui, "Moyennage");
    changed |= ui
        .add(
            egui::Slider::new(&mut settings.averaging_ms, 0.0..=2000.0)
                .step_by(10.0)
                .custom_formatter(|v, _| fr(v, 0))
                .suffix(" ms"),
        )
        .changed();

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        changed |= ui
            .checkbox(&mut settings.peak_hold, "Maintien des crêtes")
            .changed();
        if settings.peak_hold && ui.small_button("Effacer").clicked() {
            actions.reset_peaks = true;
        }
    });
    ui.checkbox(&mut view.note_markers, "Repères de notes");
    ui.checkbox(&mut view.harmonics, "Harmoniques");
    ui.checkbox(&mut view.keyboard, "Clavier");

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui.button("Figer comme référence B").clicked() {
            view.reference = Some(Box::new(snap.spectrum));
        }
        if view.reference.is_some() && ui.small_button("Effacer B").clicked() {
            view.reference = None;
        }
    });

    actions.settings_changed = changed;
    actions
}

/// Same wording as the input pair selector of the top bar.
fn pair_label((l, r): (u16, u16)) -> String {
    if l == r {
        format!("Entrée {} (mono)", l + 1)
    } else {
        format!("Entrées {}-{}", l + 1, r + 1)
    }
}

fn label(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).color(TEXT_MUTED));
}

/// Legend line under the plot: live / peaks / reference swatches.
pub fn legend(ui: &mut Ui, settings: &AnalysisSettings, view: &SpectrumView) {
    ui.horizontal(|ui| {
        swatch(ui, SIGNAL, "Direct");
        if settings.peak_hold {
            swatch(ui, PEAK, "Crêtes");
        }
        if view.reference.is_some() {
            swatch(ui, TEXT_MUTED, "Référence B");
        }
    });
}

fn swatch(ui: &mut Ui, color: Color32, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 10.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(2.0, color));
    ui.label(RichText::new(text).size(11.0).color(TEXT_SECONDARY));
    ui.add_space(8.0);
}

#[cfg(test)]
mod tests {
    use super::masking_runs;

    #[test]
    fn masking_needs_both_loud_and_close() {
        // Masked at 0, 1, 2, 4 (6 dB apart) and 9; 3 is too far apart, 5..8 too quiet.
        let a = [-20.0; 12];
        let mut b = [-40.0; 12];
        b[..3].fill(-22.0);
        b[4] = -26.0;
        b[5..9].fill(-80.0);
        b[9] = -21.0;
        // The one-point gap at 3 is bridged, the lone point 9 dropped.
        assert_eq!(masking_runs(&a, &b), vec![(0, 4)]);
        assert!(masking_runs(&[-70.0; 3], &[-70.0; 3]).is_empty());
    }
}
