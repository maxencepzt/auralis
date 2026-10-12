//! Visual check of the wgpu phosphor scope renderer with animated synthetic signals.
//! Run: `cargo run -p auralis-app --example scope_demo`

#[path = "../src/render/scope.rs"]
mod scope;
#[allow(dead_code)] // The demo only needs a few colors.
#[path = "../src/theme.rs"]
mod theme;

use std::f32::consts::TAU;

use eframe::egui;

const POINTS: usize = 2048;
const DOTS: usize = 4096;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("scope_demo")
            .with_inner_size([1200.0, 700.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "scope_demo",
        options,
        Box::new(|cc| {
            scope::init(
                cc.wgpu_render_state
                    .as_ref()
                    .ok_or("wgpu renderer required")?,
            );
            Ok(Box::new(Demo::default()))
        }),
    )
}

#[derive(Default)]
struct Demo {
    left: Vec<[f32; 2]>,
    right: Vec<[f32; 2]>,
    cloud: Vec<[f32; 2]>,
    rng: u32,
    phase: f32,
}

impl Demo {
    fn noise(&mut self) -> f32 {
        // xorshift, uniform in −1..1.
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    /// Roughly Gaussian, σ ≈ 0.33.
    fn gauss(&mut self) -> f32 {
        (self.noise() + self.noise() + self.noise()) / 3.0
    }

    fn update(&mut self, t: f32) {
        if self.rng == 0 {
            self.rng = 0x1234_5678;
        }
        self.left.clear();
        self.right.clear();
        // Three periods across the screen, the right channel drifting in phase.
        let drift = 0.35 * t;
        for i in 0..POINTS {
            let x = i as f32 / (POINTS - 1) as f32;
            let ph = 3.0 * x;
            // Sawtooth with a softened reset and a little ripple.
            let saw = 2.0 * (ph - (ph + 0.5).floor());
            let saw = saw - 0.12 * saw.powi(3) + 0.04 * (TAU * 24.0 * x + 3.0 * t).sin();
            let x = x * 2.0 - 1.0;
            self.left.push([x, 0.62 * saw]);
            self.right.push([x, 0.55 * (TAU * (ph + drift)).sin()]);
        }

        // Goniometer: correlated sines plus decorrelated noise, rotated 45° (M up, S across).
        self.cloud.clear();
        for _ in 0..DOTS {
            self.phase = (self.phase + 0.0137) % TAU;
            let s = self.phase.sin();
            let l = 0.55 * s + 0.12 * self.gauss();
            let r = 0.45 * (self.phase + 0.5).sin() + 0.12 * self.gauss();
            let k = std::f32::consts::FRAC_1_SQRT_2;
            self.cloud.push([(r - l) * k, (l + r) * k]);
        }
    }
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (t, dt) = ui.input(|i| (i.time as f32, i.stable_dt));
        self.update(t);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::ANALYSIS_BG)
                    .inner_margin(16.0),
            )
            .show(ui, |ui| {
                let full = ui.available_rect_before_wrap();
                let split = full.min.x + full.width() * 0.62;
                let wave = egui::Rect::from_min_max(full.min, egui::pos2(split - 8.0, full.max.y));
                let gonio = egui::Rect::from_center_size(
                    egui::pos2((split + 8.0 + full.max.x) * 0.5, full.center().y),
                    egui::Vec2::splat((full.max.x - split - 8.0).min(full.height())),
                );
                let painter = ui.painter();

                for rect in [wave, gonio] {
                    for k in 0..=8 {
                        let y = egui::lerp(rect.y_range(), k as f32 / 8.0);
                        painter.hline(rect.x_range(), y, (1.0, theme::GRID));
                    }
                    for k in 0..=10 {
                        let x = egui::lerp(rect.x_range(), k as f32 / 10.0);
                        painter.vline(x, rect.y_range(), (1.0, theme::GRID));
                    }
                }
                scope::paint(
                    painter,
                    wave,
                    1,
                    &[
                        scope::Trace {
                            points: &self.left,
                            color: theme::SIGNAL,
                            style: scope::Style::Line,
                        },
                        scope::Trace {
                            points: &self.right,
                            color: theme::PEAK,
                            style: scope::Style::Line,
                        },
                    ],
                    0.85,
                    dt,
                );
                scope::paint(
                    painter,
                    gonio,
                    2,
                    &[scope::Trace {
                        points: &self.cloud,
                        color: theme::SIGNAL,
                        style: scope::Style::Dots,
                    }],
                    0.9,
                    dt,
                );
                // Egui reference lines for color comparison.
                for (i, color) in [theme::SIGNAL, theme::PEAK].into_iter().enumerate() {
                    painter.hline(
                        egui::Rangef::new(wave.min.x + 8.0, wave.min.x + 80.0),
                        wave.min.y + 12.0 + 10.0 * i as f32,
                        (1.5, color),
                    );
                }
            });
        ui.ctx().request_repaint();
    }
}
