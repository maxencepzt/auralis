//! Visual check of the tuner screen with a synthetic pitch drifting around La2.
//! Run: `cargo run -p auralis-app --example tuner_demo`

#[allow(dead_code)] // The demo only builds snapshots.
#[path = "../src/engine.rs"]
mod engine;
#[allow(dead_code)] // The demo only builds snapshots.
#[path = "../src/recorder.rs"]
mod recorder;
#[allow(dead_code)]
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/screens/tuner.rs"]
mod tuner;
#[allow(dead_code)]
#[path = "../src/widgets.rs"]
mod widgets;

use auralis_dsp::notes::Notation;
use auralis_dsp::pitch::Pitch;
use eframe::egui;

fn main() -> eframe::Result {
    // Optional `TUNER_DEMO_SIZE=WxH` (points) to check the layout at other sizes.
    let size = std::env::var("TUNER_DEMO_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some([w.parse().ok()?, h.parse().ok()?])
        })
        .unwrap_or([1280.0, 760.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("tuner_demo")
            .with_inner_size(size),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "tuner_demo",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            Ok(Box::<Demo>::default())
        }),
    )
}

#[derive(Default)]
struct Demo {
    view: tuner::TunerView,
    pitch: engine::PitchSettings,
    notation: Notation,
}

/// Sawtooth-like timbre around La2, drifting ±20 cents, silent 0.8 s every 6 s.
fn synthetic(t: f64) -> engine::Snapshot {
    let mut snap = engine::Snapshot::default();
    if t % 6.0 < 5.2 {
        let cents = 20.0 * (t * 0.7).sin() + 1.5 * (t * 13.0).sin();
        let f = 110.0 * (cents / 1200.0).exp2();
        snap.pitch = Some(Pitch {
            freq_hz: f as f32,
            clarity: 0.95,
        });
        for (k, h) in snap.harmonics_db.iter_mut().enumerate() {
            let n = (k + 1) as f32;
            *h = -12.0 - 20.0 * n.log10() - 0.6 * n + 2.0 * ((t as f32) * 2.0 + n).sin();
        }
    }
    snap
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = ui.input(|i| i.time);
        let snap = synthetic(now);
        self.view.update(&snap, now);

        egui::Panel::right("settings")
            .exact_size(330.0)
            .frame(egui::Frame::new().fill(theme::APP_BG).inner_margin(16.0))
            .show(ui, |ui| {
                theme::panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::panel_title(ui, "Accordeur");
                    ui.add_space(6.0);
                    tuner::compact(ui, &snap, &self.view, self.notation);
                });
                ui.add_space(12.0);
                theme::panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::panel_title(ui, "Réglages");
                    tuner::settings_ui(ui, &mut self.view, &mut self.pitch, &mut self.notation);
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::APP_BG).inner_margin(16.0))
            .show(ui, |ui| {
                tuner::screen(ui, &snap, &self.view, self.notation);
            });
        ui.ctx().request_repaint();
    }
}
