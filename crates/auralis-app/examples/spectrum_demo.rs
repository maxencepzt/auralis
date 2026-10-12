//! Visual check of the wgpu spectrum renderer with animated synthetic curves.
//! Run: `cargo run -p auralis-app --example spectrum_demo`

#[path = "../src/render/spectrum.rs"]
mod spectrum;
#[allow(dead_code)] // The demo only needs a few colors.
#[path = "../src/theme.rs"]
mod theme;

use eframe::egui;

const POINTS: usize = 1024;
const DB_TOP: f32 = 0.0;
const DB_BOTTOM: f32 = -96.0;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("spectrum_demo")
            .with_inner_size([1200.0, 600.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "spectrum_demo",
        options,
        Box::new(|cc| {
            spectrum::init(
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
    live: Vec<f32>,
    peak: Vec<f32>,
    reference: Vec<f32>,
    rng: u32,
}

impl Demo {
    fn update_curves(&mut self, t: f32) {
        if self.live.is_empty() {
            self.rng = 0x1234_5678;
            self.peak = vec![DB_BOTTOM; POINTS];
            self.reference = (0..POINTS)
                .map(|i| -46.0 - 14.0 * i as f32 / POINTS as f32)
                .collect();
        }
        self.live.clear();
        let mut smooth = 0.0;
        for i in 0..POINTS {
            let x = i as f32 / (POINTS - 1) as f32;
            let octaves = x * 1000f32.log2(); // 20 Hz .. 20 kHz
            let freq = 20.0 * octaves.exp2();
            let mut db = -24.0 - 4.5 * (freq / 100.0).log2().max(-2.0);
            for k in 1..8 {
                let f0 = 110.0 * k as f32 * (1.0 + 0.02 * (t * 0.7).sin());
                let d = (freq / f0).log2() * 40.0;
                db = db.max(-10.0 - 4.0 * k as f32 + 2.0 * (t * 1.3 + k as f32).sin() - d * d);
            }
            // xorshift noise, lightly smoothed.
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 17;
            self.rng ^= self.rng << 5;
            smooth = 0.6 * smooth + 0.4 * (self.rng as f32 / u32::MAX as f32 - 0.5) * 10.0;
            db += smooth;
            self.live.push(db);
            self.peak[i] = (self.peak[i] - 0.15).max(db);
        }
    }
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.update_curves(ui.input(|i| i.time) as f32);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::ANALYSIS_BG)
                    .inner_margin(16.0),
            )
            .show(ui, |ui| {
                let full = ui.available_rect_before_wrap();
                let split = full.min.y + full.height() * 0.68;
                let main = egui::Rect::from_min_max(full.min, egui::pos2(full.max.x, split - 8.0));
                let small = egui::Rect::from_min_max(egui::pos2(full.min.x, split + 8.0), full.max);
                let painter = ui.painter();

                for (rect, with_extras) in [(main, true), (small, false)] {
                    for k in 0..=8 {
                        let y = egui::lerp(rect.y_range(), k as f32 / 8.0);
                        painter.hline(rect.x_range(), y, (1.0, theme::GRID));
                    }
                    for k in 0..=10 {
                        let x = egui::lerp(rect.x_range(), k as f32 / 10.0);
                        painter.vline(x, rect.y_range(), (1.0, theme::GRID));
                    }
                    spectrum::paint(
                        painter,
                        rect,
                        &spectrum::Curves {
                            live: &self.live,
                            peak: with_extras.then_some(self.peak.as_slice()),
                            compare: None,
                            reference: with_extras.then_some(self.reference.as_slice()),
                            db_top: DB_TOP,
                            db_bottom: DB_BOTTOM,
                        },
                    );
                    // Egui reference line for color comparison.
                    painter.hline(
                        egui::Rangef::new(rect.min.x + 8.0, rect.min.x + 80.0),
                        rect.min.y + 12.0,
                        (1.5, theme::SIGNAL),
                    );
                }
            });
        ui.ctx().request_repaint();
    }
}
