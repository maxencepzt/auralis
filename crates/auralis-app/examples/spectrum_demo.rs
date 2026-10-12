//! Visual check of the spectrum screen: harmonic markers, piano keyboard, comparison input
//! and masking zones, driven by animated synthetic spectra.
//! Run: `cargo run -p auralis-app --example spectrum_demo`

#[allow(dead_code)] // The demo only builds snapshots.
#[path = "../src/engine.rs"]
mod engine;
#[allow(dead_code)] // The demo only builds snapshots.
#[path = "../src/recorder.rs"]
mod recorder;
#[path = "../src/render/spectrum.rs"]
mod render_spectrum;
#[allow(dead_code)] // The demo uses the plot, not every helper.
#[path = "../src/screens/spectrum.rs"]
mod spectrum_screen;
#[allow(dead_code)]
#[path = "../src/theme.rs"]
mod theme;
#[allow(dead_code)]
#[path = "../src/widgets.rs"]
mod widgets;
// Inline `mod render { #[path] }` resolves through examples/render/, which only Windows tolerates.
mod render {
    pub(crate) use super::render_spectrum as spectrum;
}

use auralis_dsp::notes::Notation;
use auralis_dsp::pitch::Pitch;
use eframe::egui;
use engine::{F_MAX, F_MIN, SPECTRUM_POINTS};

fn main() -> eframe::Result {
    // Optional `SPECTRUM_DEMO_SIZE=WxH` (points), e.g. to see the keyboard on a narrow plot.
    let size = std::env::var("SPECTRUM_DEMO_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some([w.parse().ok()?, h.parse().ok()?])
        })
        .unwrap_or([1280.0, 640.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("spectrum_demo")
            .with_inner_size(size),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "spectrum_demo",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            render::spectrum::init(
                cc.wgpu_render_state
                    .as_ref()
                    .ok_or("wgpu renderer required")?,
            );
            Ok(Box::new(Demo::default()))
        }),
    )
}

struct Demo {
    settings: engine::AnalysisSettings,
    view: spectrum_screen::SpectrumView,
    compare: Option<(u16, u16)>,
    peak: Vec<f32>,
    rng: u32,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            settings: engine::AnalysisSettings::default(),
            view: spectrum_screen::SpectrumView::default(),
            compare: Some((2, 3)),
            peak: vec![-96.0; SPECTRUM_POINTS],
            rng: 0x1234_5678,
        }
    }
}

impl Demo {
    fn noise(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32 - 0.5
    }

    /// Live: harmonic tone on La3 (H1..H16) over a sloped floor. Entrée 2: a bass and pad
    /// hump plus a presence band, overlapping the tone in some bands.
    fn snapshot(&mut self, t: f32) -> engine::Snapshot {
        let mut snap = engine::Snapshot::default();
        let f0 = 220.0 * (1.0 + 0.004 * (t * 0.6).sin());
        snap.pitch = Some(Pitch {
            freq_hz: f0,
            clarity: 0.95,
        });
        snap.compare_active = self.compare.is_some();
        let (mut smooth_a, mut smooth_b) = (0.0, 0.0);
        for i in 0..SPECTRUM_POINTS {
            let x = i as f32 / (SPECTRUM_POINTS - 1) as f32;
            let freq = F_MIN * (F_MAX / F_MIN).powf(x);
            let octave = (freq / 1000.0).log2();

            let mut live = -58.0 - 4.0 * octave;
            for k in 1..=16 {
                let d = (freq / (k as f32 * f0)).log2() * 55.0;
                let level = -12.0 - 22.0 * (k as f32).log10() + 1.5 * (t * 1.3 + k as f32).sin();
                live = live.max(level - d * d);
            }
            smooth_a = 0.6 * smooth_a + 0.4 * self.noise() * 6.0;
            live += smooth_a;

            let hump = |center: f32, width: f32| (freq / center).log2() / width;
            let pad = -22.0 - 14.0 * hump(160.0, 1.4).powi(2);
            let presence = -34.0 - 10.0 * hump(3000.0, 0.8).powi(2);
            let mut other = (-72.0 - 3.0 * octave).max(pad).max(presence);
            smooth_b = 0.6 * smooth_b + 0.4 * self.noise() * 5.0;
            other += smooth_b + 1.0 * (t * 0.9).sin();

            snap.spectrum[i] = live;
            snap.spectrum_compare[i] = other;
            self.peak[i] = (self.peak[i] - 0.15).max(live);
        }
        snap.spectrum_peak.copy_from_slice(&self.peak);
        snap
    }
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let snap = self.snapshot(ui.input(|i| i.time) as f32);
        egui::Panel::right("settings")
            .exact_size(300.0)
            .frame(egui::Frame::new().fill(theme::APP_BG).inner_margin(16.0))
            .show(ui, |ui| {
                theme::panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::panel_title(ui, "Réglages");
                    spectrum_screen::settings_ui(
                        ui,
                        &mut self.settings,
                        &mut self.view,
                        &snap,
                        &[(0, 1), (2, 3), (4, 4)],
                        &mut self.compare,
                    );
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::APP_BG).inner_margin(16.0))
            .show(ui, |ui| {
                theme::panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        theme::panel_title(ui, "Spectre");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            spectrum_screen::legend(ui, &self.settings, &self.view);
                        });
                    });
                    let size = egui::vec2(ui.available_width(), ui.available_height() - 8.0);
                    spectrum_screen::plot(
                        ui,
                        size,
                        &snap,
                        &self.settings,
                        &self.view,
                        Notation::French,
                    );
                });
            });
        ui.ctx().request_repaint();
    }
}
