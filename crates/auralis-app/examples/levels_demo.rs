//! Visual check of the Levels & LUFS screen with synthetic, music-like levels.
//! Run: `cargo run -p auralis-app --example levels_demo`
//! Optional: `LEVELS_DEMO_SIZE=WxH` (points), `LEVELS_DEMO_K20=1` (K-20 scale, no target).

#[allow(dead_code)] // The demo only builds snapshots.
#[path = "../src/engine.rs"]
mod engine;
#[path = "../src/screens/levels.rs"]
mod levels;
#[allow(dead_code)] // The demo only builds snapshots.
#[path = "../src/recorder.rs"]
mod recorder;
#[allow(dead_code)]
#[path = "../src/theme.rs"]
mod theme;
#[allow(dead_code)]
#[path = "../src/widgets.rs"]
mod widgets;

use eframe::egui;
use engine::{LOUDNESS_HISTORY, LOUDNESS_HISTORY_HZ};

fn main() -> eframe::Result {
    let size = std::env::var("LEVELS_DEMO_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some([w.parse().ok()?, h.parse().ok()?])
        })
        .unwrap_or([1280.0, 760.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("levels_demo")
            .with_inner_size(size),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "levels_demo",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            let mut demo = Demo::default();
            if std::env::var_os("LEVELS_DEMO_K20").is_some() {
                demo.view.scale = levels::Scale::K20;
                demo.view.target = levels::Target::None;
            }
            Ok(Box::new(demo))
        }),
    )
}

#[derive(Default)]
struct Demo {
    view: levels::LevelsView,
    reset_at: f64,
}

/// Loudness drifting around −14 LUFS with a 2 Hz "beat".
fn momentary(t: f64) -> f32 {
    (-14.0 + 2.5 * (t * 0.21).sin() + 1.5 * (t * 0.9).sin() + 1.2 * (t * 2.3).sin().max(0.0)) as f32
}

fn short_term(t: f64) -> f32 {
    (-14.0 + 2.2 * (t * 0.21).sin() + 0.4 * (t * 0.9).sin()) as f32
}

fn synthetic(t: f64, since_reset: f64) -> engine::Snapshot {
    let mut snap = engine::Snapshot::default();
    let beat = (t * 2.0 * std::f64::consts::TAU).sin().max(0.0).powi(4) as f32;
    let m = momentary(t);
    for c in 0..2 {
        let pan = if c == 0 { 0.0 } else { -1.3 };
        let rms_db = m - 6.0 + pan + 4.0 * beat;
        let peak_db = (rms_db + 9.0 + 2.0 * ((t * 7.3 + c as f64).sin() as f32)).min(-0.2);
        snap.rms[c] = 10f32.powf(rms_db / 20.0);
        snap.peak[c] = 10f32.powf(peak_db / 20.0);
    }
    snap.mid_side_rms = [snap.rms[0] * 0.95, snap.rms[0] * 0.28];
    snap.mid_side_peak = [snap.peak[0] * 0.95, snap.peak[0] * 0.3];
    snap.clips = [3, 1];
    snap.momentary_lufs = Some(m);
    snap.short_term_lufs = Some(short_term(t));
    snap.integrated_s = (151.0 + since_reset) as f32;
    snap.integrated_lufs = Some(-14.4 + 0.1 * (t * 0.05).sin() as f32);
    snap.loudness_range_lu = Some(6.3);
    snap.true_peak_max_db = -0.6;
    // A gap (silence) 45 s ago, unmeasured before 55 s ago.
    for i in 0..LOUDNESS_HISTORY {
        let age = (LOUDNESS_HISTORY - 1 - i) as f64 / f64::from(LOUDNESS_HISTORY_HZ);
        let ti = t - age;
        if age < 55.0 && !(43.0..45.0).contains(&age) {
            snap.loudness_history[0][i] = momentary(ti);
            snap.loudness_history[1][i] = short_term(ti);
        }
    }
    snap
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let now = ui.input(|i| i.time);
        let dt = ui.input(|i| i.stable_dt);
        let snap = synthetic(now, now - self.reset_at);
        self.view.update(&snap, dt);

        egui::Panel::right("settings")
            .exact_size(330.0)
            .frame(egui::Frame::new().fill(theme::APP_BG).inner_margin(16.0))
            .show(ui, |ui| {
                theme::panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::panel_title(ui, "Niveaux");
                    ui.add_space(6.0);
                    levels::compact(ui, &snap, &self.view);
                });
                ui.add_space(12.0);
                theme::panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::panel_title(ui, "Réglages");
                    if levels::settings_ui(ui, &mut self.view) {
                        self.reset_at = now;
                    }
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::APP_BG).inner_margin(16.0))
            .show(ui, |ui| {
                levels::screen(ui, &snap, &self.view);
            });
        ui.ctx().request_repaint();
    }
}
