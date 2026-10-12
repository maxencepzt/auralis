//! Visual check of the stereo screen with a synthetic mix: a centred tone with decorrelated
//! noise, slowly panning, turning out of phase for 2.5 s every 7 s.
//! Run: `cargo run -p auralis-app --example stereo_demo`

#[allow(dead_code)] // The demo only builds snapshots.
#[path = "../src/engine.rs"]
mod engine;
#[allow(dead_code)] // The demo only builds snapshots.
#[path = "../src/recorder.rs"]
mod recorder;
#[allow(dead_code)] // The demo only draws dots.
#[path = "../src/render/scope.rs"]
mod render_scope;
// Inline `mod render { #[path] }` resolves through examples/render/, which only Windows tolerates.
mod render {
    pub(crate) use super::render_scope as scope;
}
#[path = "../src/screens/stereo.rs"]
mod stereo;
#[allow(dead_code)]
#[path = "../src/theme.rs"]
mod theme;
#[allow(dead_code)]
#[path = "../src/widgets.rs"]
mod widgets;

use std::f32::consts::{FRAC_PI_4, TAU};

use eframe::egui;

const RATE: f32 = 48_000.0;

fn main() -> eframe::Result {
    // Optional `STEREO_DEMO_SIZE=WxH` (points) to check the layout at other sizes.
    let size = std::env::var("STEREO_DEMO_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some([w.parse().ok()?, h.parse().ok()?])
        })
        .unwrap_or([1280.0, 760.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("stereo_demo")
            .with_inner_size(size),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "stereo_demo",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            render::scope::init(
                cc.wgpu_render_state
                    .as_ref()
                    .ok_or("wgpu renderer required")?,
            );
            let mut demo = Demo::default();
            // Optional `STEREO_DEMO_POLAR=1` to start in polar mode.
            if std::env::var_os("STEREO_DEMO_POLAR").is_some() {
                demo.view.mode = stereo::GonioMode::Polar;
            }
            Ok(Box::new(demo))
        }),
    )
}

#[derive(Default)]
struct Demo {
    view: stereo::StereoView,
    rng: u32,
}

impl Demo {
    /// Roughly Gaussian (σ ≈ 0.33) from a xorshift.
    fn gauss(&mut self) -> f32 {
        let mut sum = 0.0;
        for _ in 0..3 {
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 17;
            self.rng ^= self.rng << 5;
            sum += self.rng as f32 / u32::MAX as f32 * 2.0 - 1.0;
        }
        sum / 3.0
    }

    fn synthetic(&mut self, t: f64) -> engine::Snapshot {
        if self.rng == 0 {
            self.rng = 0x1234_5678;
        }
        let mut snap = engine::Snapshot::default();
        let cycle = (t % 7.0) as f32;
        // 0 = normal mix, 1 = out of phase, with 0.5 s ramps.
        let anti = ((cycle - 4.5) / 0.5).clamp(0.0, 1.0) * ((7.0 - cycle) / 0.5).clamp(0.0, 1.0);
        let pan = FRAC_PI_4 + 0.35 * (0.4 * t as f32).sin();
        let level = 0.55 + 0.25 * (0.23 * t as f32).sin();
        let n = snap.gonio.len();
        let (mut ll, mut rr, mut lr) = (0.0, 0.0, 0.0);
        for i in 0..n {
            let tau = (t - (n - i) as f64 / f64::from(RATE)) as f32;
            let tone = (TAU * 220.0 * tau).sin() + 0.4 * (TAU * 661.0 * tau).sin();
            let (nl, nr) = (0.35 * self.gauss(), 0.35 * self.gauss());
            let l = (1.0 - anti) * (tone * pan.cos() + nl) + anti * (tone + nl);
            let r = (1.0 - anti) * (tone * pan.sin() + nr) + anti * (-0.9 * tone + nr);
            let (l, r) = (l * level * 0.7, r * level * 0.7);
            snap.gonio[i] = [l, r];
            ll += l * l;
            rr += r * r;
            lr += l * r;
        }
        let (ms, ss) = ((ll + rr + 2.0 * lr) / 4.0, (ll + rr - 2.0 * lr) / 4.0);
        snap.correlation = lr / (ll * rr).sqrt();
        snap.balance = (rr - ll) / (rr + ll);
        snap.width = ss.sqrt() / (ms.sqrt() + ss.sqrt());
        snap.rms = [(ll / n as f32).sqrt(), (rr / n as f32).sqrt()];
        snap.peak = snap.rms.map(|x| x * 1.6);
        // Bands: mono lows, mids follow the mix, airy highs.
        snap.band_correlation = [
            0.97 - 0.2 * anti,
            snap.correlation,
            0.35 + 0.1 * (0.7 * t as f32).sin() - 0.9 * anti,
        ];
        snap.band_width = [0.06 + 0.3 * anti, snap.width, 0.42 + 0.3 * anti];
        snap
    }
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let snap = self.synthetic(ui.input(|i| i.time));

        egui::Panel::right("settings")
            .exact_size(330.0)
            .frame(egui::Frame::new().fill(theme::APP_BG).inner_margin(16.0))
            .show(ui, |ui| {
                theme::panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::panel_title(ui, "Stéréo");
                    ui.add_space(6.0);
                    stereo::compact(ui, &snap, &mut self.view);
                });
                ui.add_space(12.0);
                theme::panel().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    theme::panel_title(ui, "Réglages");
                    stereo::settings_ui(ui, &mut self.view);
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::APP_BG).inner_margin(16.0))
            .show(ui, |ui| {
                stereo::screen(ui, &snap, &mut self.view);
            });
        ui.ctx().request_repaint();
    }
}
