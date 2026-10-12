//! Application shell: top bar, navigation, settings panel and screens.

use std::time::{Duration, Instant};

use auralis_audio::{AudioInput, InputDevice, Selection, Source, Status, Waveform};
use auralis_dsp::notes::Notation;
use auralis_dsp::spectrogram::ColumnMapper;
use eframe::egui::{self, Align, Layout, RichText, Stroke, Ui, vec2};

use crate::engine::{self, AnalysisSettings, Command, Engine, SPECTROGRAM_ROWS, Snapshot};
use crate::render;
use crate::screens::levels::{self as levels_screen, LevelsView};
use crate::screens::scope::{self as scope_screen, ScopeView};
use crate::screens::spectrogram::{self as spectrogram_screen, SpectrogramView};
use crate::screens::spectrum::{self as spectrum_screen, SpectrumView};
use crate::screens::stereo::{self as stereo_screen, StereoView};
use crate::screens::tuner::{self as tuner_screen, TunerView};
use crate::settings::{self, Settings};
use crate::theme::{self, ALERT, BORDER, PEAK, SIGNAL, TEXT, TEXT_MUTED, TEXT_SECONDARY, fr};
use crate::widgets;

/// How long a status message (recording result) stays.
const TOAST_DURATION: Duration = Duration::from_secs(6);
/// Space kept for the live indicator, record, freeze and settings buttons.
const TOP_BAR_RIGHT_WIDTH: f32 = 340.0;

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Overview,
    Spectrum,
    Spectrogram,
    Scope,
    Levels,
    Stereo,
    Tuner,
}

impl Screen {
    const ALL: [Screen; 7] = [
        Screen::Overview,
        Screen::Spectrum,
        Screen::Spectrogram,
        Screen::Scope,
        Screen::Levels,
        Screen::Stereo,
        Screen::Tuner,
    ];

    fn label(self) -> &'static str {
        match self {
            Screen::Overview => "Vue d'ensemble",
            Screen::Spectrum => "Spectre",
            Screen::Spectrogram => "Spectrogramme",
            Screen::Scope => "Oscilloscope",
            Screen::Levels => "Niveaux & LUFS",
            Screen::Stereo => "Stéréo",
            Screen::Tuner => "Accordeur",
        }
    }
}

pub struct AuralisApp {
    audio: AudioInput,
    engine: Engine,
    snap: Snapshot,
    analysis: AnalysisSettings,
    spectrum_view: SpectrumView,
    spectrogram_view: SpectrogramView,
    scope_view: ScopeView,
    tuner_view: TunerView,
    /// Row to frequency mapping for spectrogram axis labels.
    axis_mapper: ColumnMapper,
    column_buf: Vec<f32>,
    spectrogram_generation: u32,
    notation: Notation,
    frozen: bool,
    screen: Screen,
    show_settings: bool,
    selection: Selection,
    devices: Vec<InputDevice>,
    devices_listed: bool,
    /// Fixed buffer sizes the selected device accepts (ASIO), if any.
    buffer_range: Option<(u32, u32)>,
    levels_view: LevelsView,
    stereo_view: StereoView,
    stats: Stats,
    /// Last settings written to disk.
    saved: Settings,
    saved_at: Instant,
    /// Short status message in the top bar (recording result) and when it appeared.
    toast: Option<(String, egui::Color32, Instant)>,
}

impl AuralisApp {
    pub fn new(cc: &eframe::CreationContext<'_>, saved: Settings) -> std::io::Result<Self> {
        theme::install(&cc.egui_ctx);
        auralis_audio::set_asio_enabled(saved.asio);
        // The last device is reopened even if absent: the supervisor waits for it.
        let selection = Selection {
            source: match &saved.input.device_id {
                Some(id) => Source::Device {
                    id: id.clone(),
                    name: saved.input.device_name.clone(),
                },
                None => Source::Generator,
            },
            pair: saved.input.pair,
            buffer_frames: saved.input.buffer_frames,
            pair_b: saved.input.pair_b,
        };
        let (audio, streams) = AudioInput::start(selection.clone())?;
        let generator = &audio.generator;
        generator.set_waveform(saved.generator.waveform);
        generator.set_freq_hz(saved.generator.freq_hz);
        generator.set_level_db(saved.generator.level_db);
        let analysis = saved.analysis;
        let engine = engine::spawn(streams, analysis)?;
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            render::spectrum::init(rs);
            render::scope::init(rs);
            render::spectrogram::init(rs, SPECTROGRAM_ROWS as u32, engine::SPECTROGRAM_CAPACITY);
        }
        let buffer_range = saved
            .input
            .device_id
            .as_deref()
            .and_then(auralis_audio::buffer_size_range);
        let s = &saved;
        Ok(Self {
            audio,
            engine,
            snap: Snapshot::default(),
            analysis,
            spectrum_view: SpectrumView {
                note_markers: s.note_markers,
                harmonics: s.harmonics,
                keyboard: s.keyboard,
                ..SpectrumView::default()
            },
            spectrogram_view: SpectrogramView {
                palette: s.spectrogram.palette,
                seconds: s.spectrogram.seconds,
                range_db: s.spectrogram.range_db,
                vertical: s.spectrogram.vertical,
            },
            scope_view: {
                let mut v = ScopeView::default();
                v.display = s.scope.display;
                v.persistence = s.scope.persistence;
                v.auto_gain = s.scope.auto_gain;
                v
            },
            tuner_view: {
                let mut v = TunerView::default();
                v.a4_hz = s.tuner.a4_hz;
                v
            },
            axis_mapper: spectrogram_screen::axis_mapper(analysis.spectrogram_scale),
            column_buf: Vec::new(),
            spectrogram_generation: 0,
            notation: s.tuner.notation,
            frozen: false,
            screen: s.screen,
            show_settings: s.show_settings,
            selection,
            devices: auralis_audio::list_input_devices(),
            devices_listed: true,
            buffer_range,
            levels_view: {
                let mut v = LevelsView::default();
                v.target = s.levels.target;
                v.scale = s.levels.scale;
                v.hold = s.levels.hold;
                v
            },
            stereo_view: {
                let mut v = StereoView::default();
                v.mode = s.stereo.mode;
                v.persistence = s.stereo.persistence;
                v.zoom = s.stereo.zoom;
                v.auto_gain = s.stereo.auto_gain;
                v.mono_alert = s.stereo.mono_alert;
                v
            },
            stats: Stats::new(),
            saved,
            saved_at: Instant::now(),
            toast: None,
        })
    }

    /// Current state as persisted settings.
    fn settings(&self, window_size: Option<[f32; 2]>) -> Settings {
        let g = &self.audio.generator;
        Settings {
            window_size,
            screen: self.screen,
            show_settings: self.show_settings,
            asio: auralis_audio::asio_enabled(),
            input: settings::Input {
                device_id: match &self.selection.source {
                    Source::Device { id, .. } => Some(id.clone()),
                    Source::Generator => None,
                },
                device_name: match &self.selection.source {
                    Source::Device { name, .. } => name.clone(),
                    Source::Generator => String::new(),
                },
                pair: self.selection.pair,
                buffer_frames: self.selection.buffer_frames,
                pair_b: self.selection.pair_b,
            },
            generator: settings::Generator {
                waveform: g.waveform(),
                freq_hz: g.freq_hz(),
                level_db: g.level_db(),
            },
            analysis: self.analysis,
            note_markers: self.spectrum_view.note_markers,
            harmonics: self.spectrum_view.harmonics,
            keyboard: self.spectrum_view.keyboard,
            spectrogram: settings::Spectrogram {
                palette: self.spectrogram_view.palette,
                seconds: self.spectrogram_view.seconds,
                range_db: self.spectrogram_view.range_db,
                vertical: self.spectrogram_view.vertical,
            },
            scope: settings::Scope {
                display: self.scope_view.display,
                persistence: self.scope_view.persistence,
                auto_gain: self.scope_view.auto_gain,
            },
            tuner: settings::Tuner {
                a4_hz: self.tuner_view.a4_hz,
                notation: self.notation,
            },
            levels: settings::Levels {
                target: self.levels_view.target,
                scale: self.levels_view.scale,
                hold: self.levels_view.hold,
            },
            stereo: settings::Stereo {
                mode: self.stereo_view.mode,
                persistence: self.stereo_view.persistence,
                zoom: self.stereo_view.zoom,
                auto_gain: self.stereo_view.auto_gain,
                mono_alert: self.stereo_view.mono_alert,
            },
        }
    }

    /// Saves at most every 2 s, and only when something changed.
    fn autosave(&mut self, ui: &Ui) {
        if self.saved_at.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.saved_at = Instant::now();
        let size = ui
            .input(|i| i.viewport().inner_rect)
            .map(|r| [r.width(), r.height()]);
        let current = self.settings(size.or(self.saved.window_size));
        if current != self.saved {
            settings::save(&current);
            self.saved = current;
        }
    }

    fn select(&mut self, selection: Selection) {
        if selection != self.selection {
            self.selection = selection.clone();
            self.audio.select(selection);
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, status: &Status) {
        ui.horizontal_centered(|ui| {
            logo(ui);
            ui.add_space(16.0);
            self.input_selector(ui);
            self.pair_selector(ui, status);
            self.buffer_selector(ui, status);
            // Chips are dropped when the window is too narrow for them and the right-hand group.
            let room = ui.available_width() - TOP_BAR_RIGHT_WIDTH;
            if let Status::Running(info) = status
                && room > 80.0
            {
                chip(
                    ui,
                    &format!("{} kHz", fr(f64::from(info.sample_rate) / 1000.0, 1)),
                );
                if let Some(frames) = info.buffer_frames
                    && room > 240.0
                {
                    let ms = f64::from(frames) * 1000.0 / f64::from(info.sample_rate);
                    chip(ui, &format!("{frames} éch. · {} ms", fr(ms, 1)));
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .selectable_label(self.show_settings, "⚙ Réglages")
                    .clicked()
                {
                    self.show_settings = !self.show_settings;
                }
                // IBM Plex has no "●": leave room in the label and paint the dot.
                let record = ui.button(RichText::new("    30 s").color(ALERT));
                let dot = record.rect.left_center() + vec2(15.0, 0.0);
                ui.painter().circle_filled(dot, 4.5, ALERT);
                let record = record.on_hover_text(
                    "Enregistrer les 30 dernières secondes en WAV (dossier Musique / Auralis)",
                );
                if record.clicked() {
                    let _ = self.engine.commands.send(Command::SaveRecording);
                    self.toast = Some(("Enregistrement…".into(), TEXT_MUTED, Instant::now()));
                }
                let freeze = if self.frozen {
                    "▶ Reprendre"
                } else {
                    "⏸ Figer"
                };
                if ui.selectable_label(self.frozen, freeze).clicked() {
                    self.frozen = !self.frozen;
                }
                ui.add_space(8.0);
                live_indicator(ui, status, self.frozen);
            });
        });
    }

    fn input_selector(&mut self, ui: &mut Ui) {
        let current = match &self.selection.source {
            Source::Generator => "Générateur de test".to_owned(),
            Source::Device { name, .. } => name.clone(),
        };
        let mut picked = None;
        let popup = egui::ComboBox::from_id_salt("input")
            .selected_text(current)
            .width(260.0)
            .truncate()
            .show_ui(ui, |ui| {
                // Re-enumerate each time the list opens so newly plugged devices show up.
                if !self.devices_listed {
                    self.devices = auralis_audio::list_input_devices();
                    self.devices_listed = true;
                }
                let is_gen = self.selection.source == Source::Generator;
                if ui.selectable_label(is_gen, "Générateur de test").clicked() {
                    picked = Some(Source::Generator);
                }
                ui.separator();
                if self.devices.is_empty() {
                    ui.label(RichText::new("Aucune entrée audio détectée").color(TEXT_MUTED));
                }
                let mut last_host = "";
                for d in &self.devices {
                    if d.host != last_host {
                        last_host = d.host;
                        ui.label(RichText::new(d.host).size(11.0).color(TEXT_MUTED));
                    }
                    let selected =
                        matches!(&self.selection.source, Source::Device { id, .. } if *id == d.id);
                    let text = format!("{}  ({} can.)", d.name, d.channels);
                    if ui.selectable_label(selected, text).clicked() {
                        picked = Some(Source::Device {
                            id: d.id.clone(),
                            name: d.name.clone(),
                        });
                    }
                }
            });
        if popup.inner.is_none() {
            self.devices_listed = false;
        }
        if let Some(source) = picked {
            let channels = self.channels_of(&source);
            let pair = if self.selection.pair.1 < channels {
                self.selection.pair
            } else {
                (0, 1.min(channels.saturating_sub(1)))
            };
            self.buffer_range = match &source {
                Source::Device { id, .. } => auralis_audio::buffer_size_range(id),
                Source::Generator => None,
            };
            let buffer_frames = self.selection.buffer_frames;
            // A comparison pair belongs to the previous device.
            self.select(Selection {
                source,
                pair,
                buffer_frames,
                pair_b: None,
            });
        }
    }

    fn buffer_selector(&mut self, ui: &mut Ui, status: &Status) {
        let Some((min, max)) = self.buffer_range else {
            return;
        };
        let options: Vec<(u32, String)> = [64, 128, 256, 512]
            .into_iter()
            .filter(|n| (min..=max).contains(n))
            .map(|n| (n, n.to_string()))
            .collect();
        if options.len() < 2 {
            return;
        }
        let actual = match status {
            Status::Running(info) => info.buffer_frames,
            _ => None,
        };
        let mut frames = self.selection.buffer_frames.or(actual).unwrap_or(0);
        let labels: Vec<(u32, &str)> = options.iter().map(|(n, l)| (*n, l.as_str())).collect();
        if widgets::segmented(ui, &mut frames, &labels) {
            self.select(Selection {
                buffer_frames: Some(frames),
                ..self.selection.clone()
            });
        }
    }

    fn channels_of(&self, source: &Source) -> u16 {
        match source {
            Source::Generator => 2,
            Source::Device { id, .. } => self
                .devices
                .iter()
                .find(|d| d.id == *id)
                .map_or(2, |d| d.channels),
        }
    }

    fn pair_selector(&mut self, ui: &mut Ui, status: &Status) {
        let channels = match status {
            Status::Running(info) => info.channels,
            _ => self.channels_of(&self.selection.source),
        };
        let pairs = channel_pairs(channels);
        let current = pair_label(self.selection.pair);
        let mut picked = None;
        ui.add_enabled_ui(pairs.len() > 1, |ui| {
            egui::ComboBox::from_id_salt("pair")
                .selected_text(current)
                .width(110.0)
                .show_ui(ui, |ui| {
                    for &p in &pairs {
                        if ui
                            .selectable_label(p == self.selection.pair, pair_label(p))
                            .clicked()
                        {
                            picked = Some(p);
                        }
                    }
                });
        });
        if let Some(pair) = picked {
            self.select(Selection {
                pair,
                ..self.selection.clone()
            });
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(8.0);
        for s in Screen::ALL {
            let selected = self.screen == s;
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 34.0), egui::Sense::click());
            let painter = ui.painter();
            if selected || response.hovered() {
                let fill = if selected {
                    theme::PANEL_BG
                } else {
                    theme::TOPBAR_BG
                };
                painter.rect_filled(rect, 6, fill);
            }
            if selected {
                let bar = egui::Rect::from_min_size(rect.min + vec2(0.0, 8.0), vec2(3.0, 18.0));
                painter.rect_filled(bar, 2, SIGNAL);
            }
            painter.text(
                rect.left_center() + vec2(14.0, 0.0),
                egui::Align2::LEFT_CENTER,
                s.label(),
                egui::FontId::proportional(13.0),
                if selected { TEXT } else { TEXT_SECONDARY },
            );
            if response.clicked() {
                self.screen = s;
            }
        }

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(8.0);
            let latency = self.stats.latency.map_or("—".to_owned(), |l| {
                format!("{} ms", fr(l.driver + l.analysis + l.display, 0))
            });
            let row = stat_row(ui, "Latence", &latency);
            if let Some(l) = self.stats.latency {
                // WASAPI and some ASIO drivers report no capture delay (0): say so.
                let driver = if l.driver > 0.05 {
                    format!("{} ms", fr(l.driver, 1))
                } else {
                    "non communiquée".to_owned()
                };
                row.on_hover_text(format!(
                    "Pilote : {driver}\nAttente et analyse : {} ms\nAffichage : {} ms",
                    fr(l.analysis, 1),
                    fr(l.display, 1)
                ));
            }
            stat_row(ui, "Images/s", &fr(self.stats.fps, 0));
            stat_row(ui, "CPU", &format!("{} %", fr(self.stats.cpu, 1)));
            ui.separator();
        });
    }

    fn settings_panel(&mut self, ui: &mut Ui) {
        theme::panel_title(ui, "Réglages");
        ui.add_space(8.0);
        if auralis_audio::asio_available() {
            self.asio_toggle(ui);
            ui.add_space(10.0);
            ui.separator();
        }
        if self.selection.source == Source::Generator {
            ui.label(RichText::new("Générateur").color(TEXT_SECONDARY));
            let generator = self.audio.generator.clone();
            let mut wave = generator.waveform();
            let options = [
                (Waveform::Sine, "Sinus"),
                (Waveform::Saw, "Scie"),
                (Waveform::Square, "Carré"),
                (Waveform::PinkNoise, "Rose"),
                (Waveform::Sweep, "Balayage"),
            ];
            if widgets::segmented(ui, &mut wave, &options) {
                generator.set_waveform(wave);
            }
            ui.add_space(6.0);

            let mut freq = generator.freq_hz();
            let sweep = wave == Waveform::Sweep || wave == Waveform::PinkNoise;
            ui.add_enabled_ui(!sweep, |ui| {
                ui.label(RichText::new("Fréquence").color(TEXT_MUTED));
                let slider = egui::Slider::new(&mut freq, 20.0..=20_000.0)
                    .logarithmic(true)
                    .custom_formatter(|v, _| fr(v, if v < 100.0 { 1 } else { 0 }))
                    .custom_parser(parse_fr)
                    .suffix(" Hz");
                if ui.add(slider).changed() {
                    generator.set_freq_hz(freq);
                }
            });

            let mut level = generator.level_db();
            ui.label(RichText::new("Niveau (crête)").color(TEXT_MUTED));
            let slider = egui::Slider::new(&mut level, -60.0..=0.0)
                .custom_formatter(|v, _| fr(v, 1))
                .custom_parser(parse_fr)
                .suffix(" dBFS");
            if ui.add(slider).changed() {
                generator.set_level_db(level);
            }
            ui.add_space(10.0);
            ui.separator();
        }

        match self.screen {
            Screen::Spectrum => {
                ui.label(RichText::new("Spectre").color(TEXT_SECONDARY));
                let pairs = channel_pairs(self.channels_of(&self.selection.source));
                let mut compare = self.selection.pair_b;
                let actions = spectrum_screen::settings_ui(
                    ui,
                    &mut self.analysis,
                    &mut self.spectrum_view,
                    &self.snap,
                    &pairs,
                    &mut compare,
                );
                if actions.compare_changed {
                    self.select(Selection {
                        pair_b: compare,
                        ..self.selection.clone()
                    });
                }
                if actions.settings_changed {
                    self.send_analysis_settings();
                }
                if actions.reset_peaks {
                    let _ = self.engine.commands.send(Command::ResetPeaks);
                }
            }
            Screen::Spectrogram => {
                ui.label(RichText::new("Spectrogramme").color(TEXT_SECONDARY));
                if spectrogram_screen::settings_ui(
                    ui,
                    &mut self.spectrogram_view,
                    &mut self.analysis.spectrogram_scale,
                ) {
                    self.axis_mapper =
                        spectrogram_screen::axis_mapper(self.analysis.spectrogram_scale);
                    self.send_analysis_settings();
                }
            }
            Screen::Scope => {
                ui.label(RichText::new("Oscilloscope").color(TEXT_SECONDARY));
                if scope_screen::settings_ui(ui, &mut self.analysis.scope, &mut self.scope_view) {
                    self.send_analysis_settings();
                }
            }
            Screen::Levels => {
                ui.label(RichText::new("Niveaux & LUFS").color(TEXT_SECONDARY));
                if levels_screen::settings_ui(ui, &mut self.levels_view) {
                    let _ = self.engine.commands.send(Command::ResetLoudness);
                }
            }
            Screen::Stereo => {
                ui.label(RichText::new("Stéréo").color(TEXT_SECONDARY));
                stereo_screen::settings_ui(ui, &mut self.stereo_view);
            }
            Screen::Tuner => {
                ui.label(RichText::new("Accordeur").color(TEXT_SECONDARY));
                if tuner_screen::settings_ui(
                    ui,
                    &mut self.tuner_view,
                    &mut self.analysis.pitch,
                    &mut self.notation,
                ) {
                    self.send_analysis_settings();
                }
            }
            _ => {}
        }
    }

    /// ASIO is opt-in: drivers are only loaded once the user enables them.
    fn asio_toggle(&mut self, ui: &mut Ui) {
        let mut enabled = auralis_audio::asio_enabled();
        if ui
            .checkbox(&mut enabled, "Pilotes ASIO")
            .on_hover_text(
                "Latence plus faible avec une interface ASIO (table de mixage, carte son pro). \
                 Désactivé, Auralis n'utilise que WASAPI et ne charge aucun pilote ASIO.",
            )
            .changed()
        {
            auralis_audio::set_asio_enabled(enabled);
            self.devices = auralis_audio::list_input_devices();
            let on_asio = matches!(&self.selection.source, Source::Device { id, .. } if id.starts_with("asio:"));
            if !enabled && on_asio {
                self.buffer_range = None;
                self.select(Selection {
                    source: Source::Generator,
                    pair: (0, 1),
                    buffer_frames: None,
                    pair_b: None,
                });
            }
        }
        ui.label(
            RichText::new("Les entrées ASIO apparaissent dans le sélecteur d'entrée.")
                .size(11.0)
                .color(TEXT_MUTED),
        );
    }

    fn send_analysis_settings(&self) {
        let _ = self.engine.commands.send(Command::Settings(self.analysis));
    }

    /// Feeds new spectrogram columns to the GPU, even when no spectrogram is visible.
    fn upload_columns(&mut self, frame: &eframe::Frame) {
        let available = self.engine.columns.slots() / SPECTROGRAM_ROWS * SPECTROGRAM_ROWS;
        let Ok(chunk) = self.engine.columns.read_chunk(available) else {
            return;
        };
        let (a, b) = chunk.as_slices();
        self.column_buf.clear();
        self.column_buf.extend_from_slice(a);
        self.column_buf.extend_from_slice(b);
        chunk.commit_all();
        let Some(rs) = frame.wgpu_render_state() else {
            return;
        };
        if self.snap.spectrogram_generation != self.spectrogram_generation {
            self.spectrogram_generation = self.snap.spectrogram_generation;
            render::spectrogram::clear(rs);
        }
        if !self.frozen && !self.column_buf.is_empty() {
            render::spectrogram::upload(rs, &self.column_buf);
        }
    }

    fn spectrum_panel(&mut self, ui: &mut Ui, height: f32) {
        theme::panel().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::panel_title(ui, "Spectre");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    spectrum_screen::legend(ui, &self.analysis, &self.spectrum_view);
                });
            });
            let size = vec2(ui.available_width(), (height - 50.0).max(140.0));
            spectrum_screen::plot(
                ui,
                size,
                &self.snap,
                &self.analysis,
                &self.spectrum_view,
                self.notation,
            );
        });
    }

    fn spectrogram_panel(&mut self, ui: &mut Ui, height: f32, seconds: f32, legend: bool) {
        theme::panel().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::panel_title(ui, "Spectrogramme");
            let size = vec2(ui.available_width(), (height - 50.0).max(120.0));
            spectrogram_screen::plot(
                ui,
                size,
                &self.snap,
                &self.spectrogram_view,
                seconds,
                &self.axis_mapper,
                self.notation,
                legend,
            );
        });
    }

    fn tuner_compact(&mut self, ui: &mut Ui) {
        theme::panel().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::panel_title(ui, "Accordeur");
            tuner_screen::compact(ui, &self.snap, &self.tuner_view, self.notation);
        });
    }

    fn overview(&mut self, ui: &mut Ui) {
        let wide = ui.available_width() > 760.0;
        let side_width = 300.0;
        if wide {
            ui.horizontal_top(|ui| {
                let main_width = ui.available_width() - side_width - 12.0;
                let h = ui.available_height();
                ui.vertical(|ui| {
                    ui.set_width(main_width);
                    self.spectrum_panel(ui, h * 0.56);
                    ui.add_space(12.0);
                    self.spectrogram_panel(ui, h * 0.44 - 12.0, 8.0, false);
                });
                ui.vertical(|ui| {
                    ui.set_width(side_width);
                    egui::ScrollArea::vertical()
                        .id_salt("overview-side")
                        .show(ui, |ui| self.side_column(ui));
                });
            });
        } else {
            egui::ScrollArea::vertical().show(ui, |ui| {
                self.side_column(ui);
                ui.add_space(12.0);
                self.spectrum_panel(ui, 360.0);
                ui.add_space(12.0);
                self.spectrogram_panel(ui, 260.0, 8.0, false);
            });
        }
    }

    /// Overview's right column: levels, stereo and tuner summaries.
    fn side_column(&mut self, ui: &mut Ui) {
        theme::panel().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::panel_title(ui, "Niveaux");
            levels_screen::compact(ui, &self.snap, &self.levels_view);
        });
        ui.add_space(12.0);
        theme::panel().show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::panel_title(ui, "Stéréo");
            stereo_screen::compact(ui, &self.snap, &mut self.stereo_view);
        });
        ui.add_space(12.0);
        self.tuner_compact(ui);
    }
}

impl eframe::App for AuralisApp {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if !self.frozen {
            self.snap = *self.engine.snapshots.read();
        }
        self.upload_columns(frame);
        if let Ok(result) = self.engine.saved.try_recv() {
            self.toast = Some(match result {
                Ok(path) => {
                    let name = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                    (format!("Enregistré : {name}"), SIGNAL, Instant::now())
                }
                Err(message) => (message, ALERT, Instant::now()),
            });
        }
        let now = ui.input(|i| i.time);
        self.tuner_view.update(&self.snap, now);
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        self.levels_view.update(&self.snap, dt);
        self.spectrum_view.a4_hz = self.tuner_view.a4_hz;
        let status = self.audio.status();
        self.stats.update(ui, &self.snap);

        egui::Panel::top("topbar")
            .exact_size(52.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::TOPBAR_BG)
                    .stroke(Stroke::new(1.0, BORDER))
                    .inner_margin(egui::Margin::symmetric(16, 0)),
            )
            .show(ui, |ui| self.top_bar(ui, &status));

        egui::Panel::left("nav")
            .exact_size(196.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(theme::TOPBAR_BG)
                    .inner_margin(egui::Margin::symmetric(10, 8)),
            )
            .show(ui, |ui| self.sidebar(ui));

        if self.show_settings {
            egui::Panel::right("settings")
                .exact_size(300.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(theme::TOPBAR_BG)
                        .inner_margin(egui::Margin::same(16)),
                )
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.settings_panel(ui));
                });
        }

        egui::CentralPanel::no_frame()
            .frame(
                egui::Frame::new()
                    .fill(theme::APP_BG)
                    .inner_margin(egui::Margin::same(16)),
            )
            .show(ui, |ui| {
                if let Status::Disconnected { name, reason } = &status {
                    disconnected_banner(ui, name, reason);
                    ui.add_space(12.0);
                }
                let h = ui.available_height();
                match self.screen {
                    Screen::Overview => self.overview(ui),
                    Screen::Spectrum => self.spectrum_panel(ui, h),
                    Screen::Scope => scope_screen::screen(
                        ui,
                        &self.snap,
                        &self.analysis.scope,
                        &mut self.scope_view,
                    ),
                    Screen::Tuner => {
                        tuner_screen::screen(ui, &self.snap, &self.tuner_view, self.notation)
                    }
                    Screen::Spectrogram => {
                        let seconds = self.spectrogram_view.seconds;
                        self.spectrogram_panel(ui, h, seconds, true);
                    }
                    Screen::Levels => levels_screen::screen(ui, &self.snap, &self.levels_view),
                    Screen::Stereo => stereo_screen::screen(ui, &self.snap, &mut self.stereo_view),
                }
            });

        if let Some((text, color, at)) = &self.toast
            && at.elapsed() < TOAST_DURATION
        {
            egui::Area::new(egui::Id::new("toast"))
                .anchor(egui::Align2::RIGHT_TOP, vec2(-16.0, 60.0))
                .show(ui.ctx(), |ui| {
                    theme::panel().show(ui, |ui| {
                        ui.label(RichText::new(text).color(*color));
                    });
                });
        }
        self.autosave(ui);

        // Continuous repaint while audio flows; otherwise just poll the status.
        if matches!(status, Status::Running(_)) {
            ui.ctx().request_repaint();
        } else {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self) {
        let current = self.settings(self.saved.window_size);
        if current != self.saved {
            settings::save(&current);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::APP_BG.to_normalized_gamma_f32()
    }
}

fn channel_pairs(channels: u16) -> Vec<(u16, u16)> {
    let mut pairs: Vec<_> = (0..channels / 2).map(|k| (2 * k, 2 * k + 1)).collect();
    if channels % 2 == 1 {
        pairs.push((channels - 1, channels - 1));
    }
    pairs
}

fn pair_label((l, r): (u16, u16)) -> String {
    if l == r {
        format!("Entrée {} (mono)", l + 1)
    } else {
        format!("Entrées {}-{}", l + 1, r + 1)
    }
}

fn parse_fr(s: &str) -> Option<f64> {
    s.trim()
        .replace(',', ".")
        .replace('\u{2212}', "-")
        .trim_end_matches(|c: char| c.is_alphabetic() || c.is_whitespace())
        .parse()
        .ok()
}

fn logo(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(26.0, 20.0), egui::Sense::hover());
    let points: Vec<_> = (0..=26)
        .map(|i| {
            let t = i as f32 / 26.0;
            let y =
                (t * std::f32::consts::TAU * 1.5).sin() * 6.0 * (1.0 - (2.0 * t - 1.0).abs() * 0.5);
            egui::pos2(rect.left() + t * rect.width(), rect.center().y - y)
        })
        .collect();
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(2.0, SIGNAL)));
    ui.label(
        RichText::new("Auralis")
            .font(egui::FontId::new(18.0, theme::semibold()))
            .color(TEXT),
    );
}

fn chip(ui: &mut Ui, text: &str) {
    // Painted by hand: a Frame would stretch to the full top-bar height.
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), theme::mono(11.0), TEXT_SECONDARY);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(20.0, 8.0), egui::Sense::hover());
    ui.painter().rect(
        rect,
        12,
        theme::PANEL_BG,
        Stroke::new(1.0, BORDER),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, TEXT_SECONDARY);
}

fn live_indicator(ui: &mut Ui, status: &Status, frozen: bool) {
    let (color, text) = match status {
        _ if frozen => (PEAK, "Figé"),
        Status::Running(_) => (SIGNAL, "En direct"),
        Status::Starting => (TEXT_MUTED, "Démarrage"),
        Status::Disconnected { .. } => (ALERT, "Déconnecté"),
    };
    // Right-to-left layout: label first, then the dot ends up on its left.
    ui.label(RichText::new(text).color(color));
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
    let pulse = if matches!(status, Status::Running(_)) && !frozen {
        let t = ui.input(|i| i.time) as f32;
        0.55 + 0.45 * (t * 3.0).sin().abs()
    } else {
        1.0
    };
    ui.painter()
        .circle_filled(rect.center(), 6.0, color.gamma_multiply(0.18 * pulse));
    ui.painter()
        .circle_filled(rect.center(), 3.5, color.gamma_multiply(pulse));
}

fn stat_row(ui: &mut Ui, label: &str, value: &str) -> egui::Response {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.0).color(TEXT_MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .font(theme::mono(11.0))
                    .color(TEXT_SECONDARY),
            );
        });
    })
    .response
}

fn disconnected_banner(ui: &mut Ui, name: &str, reason: &str) {
    egui::Frame::new()
        .fill(ALERT.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0, ALERT))
        .corner_radius(theme::PANEL_RADIUS)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("Entrée indisponible : {name}")).color(TEXT).strong());
            let hint = if reason.contains("ASIO désactivés") {
                "Coche « Pilotes ASIO » dans les réglages ou choisis une autre entrée."
            } else {
                "Reconnexion automatique dès qu'elle revient. Vérifie le câble USB ou choisis une autre entrée."
            };
            ui.label(RichText::new(hint).color(TEXT_SECONDARY));
            ui.label(RichText::new(reason).size(11.0).color(TEXT_MUTED));
        });
}

/// Sidebar figures: process CPU, frame rate, sound-to-screen latency.
struct Stats {
    system: sysinfo::System,
    pid: Option<sysinfo::Pid>,
    cores: f32,
    last_cpu: Instant,
    cpu: f64,
    fps: f64,
    latency: Option<Latency>,
}

/// Sound-to-screen latency per stage, in ms.
#[derive(Clone, Copy)]
struct Latency {
    driver: f64,
    analysis: f64,
    /// One queued frame (`SurfaceConfig::LOW_LATENCY`).
    display: f64,
}

impl Stats {
    fn new() -> Self {
        Self {
            system: sysinfo::System::new(),
            pid: sysinfo::get_current_pid().ok(),
            cores: std::thread::available_parallelism().map_or(1, |n| n.get()) as f32,
            last_cpu: Instant::now(),
            cpu: 0.0,
            fps: 0.0,
            latency: None,
        }
    }

    fn update(&mut self, ui: &Ui, snap: &Snapshot) {
        let dt = f64::from(ui.input(|i| i.unstable_dt));
        if dt > 0.0 {
            self.fps += (1.0 / dt - self.fps) * 0.05;
        }
        self.latency = snap.captured_at.map(|t| {
            let driver = f64::from(snap.driver_latency_ms);
            let now = Latency {
                driver,
                analysis: t.elapsed().as_secs_f64() * 1000.0 - driver,
                display: dt * 1000.0,
            };
            let smooth = |prev: f64, x: f64| prev + (x - prev) * 0.05;
            self.latency.map_or(now, |p| Latency {
                driver: smooth(p.driver, now.driver),
                analysis: smooth(p.analysis, now.analysis),
                display: smooth(p.display, now.display),
            })
        });
        if self.last_cpu.elapsed() >= Duration::from_secs(1)
            && let Some(pid) = self.pid
        {
            self.last_cpu = Instant::now();
            self.system.refresh_processes_specifics(
                sysinfo::ProcessesToUpdate::Some(&[pid]),
                true,
                sysinfo::ProcessRefreshKind::nothing().with_cpu(),
            );
            if let Some(p) = self.system.process(pid) {
                self.cpu = f64::from(p.cpu_usage() / self.cores);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_cover_odd_channel_counts() {
        assert_eq!(channel_pairs(1), vec![(0, 0)]);
        assert_eq!(channel_pairs(2), vec![(0, 1)]);
        assert_eq!(channel_pairs(5), vec![(0, 1), (2, 3), (4, 4)]);
    }

    #[test]
    fn parses_french_numbers() {
        assert_eq!(
            parse_fr("1 234,5 Hz".replace(' ', "").as_str()),
            Some(1234.5)
        );
        assert_eq!(parse_fr("\u{2212}12,5"), Some(-12.5));
    }
}
