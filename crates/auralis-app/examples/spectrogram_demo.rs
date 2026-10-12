//! Visual check of the wgpu spectrogram with a synthetic signal:
//! `cargo run -p auralis-app --example spectrogram_demo`.

#[path = "../src/render/spectrogram.rs"]
mod spectrogram;
#[allow(dead_code)] // the demo only needs a couple of colors
#[path = "../src/theme.rs"]
mod theme;

use eframe::{egui, egui_wgpu};
use spectrogram::{Palette, View};

const ROWS: u32 = 512;
const CAPACITY: u32 = 5625; // 60 s
const COLUMNS_PER_SECOND: f64 = CAPACITY as f64 / 60.0;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("spectrogram demo")
            .with_inner_size([1200.0, 700.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "spectrogram demo",
        options,
        Box::new(|cc| {
            let rs = cc.wgpu_render_state.clone().expect("wgpu renderer");
            spectrogram::init(&rs, ROWS, CAPACITY);
            Ok(Box::new(Demo {
                rs,
                start: std::time::Instant::now(),
                generated: 0,
                seed: 1,
                columns: Vec::new(),
            }))
        }),
    )
}

struct Demo {
    rs: egui_wgpu::RenderState,
    start: std::time::Instant,
    generated: u64,
    seed: u32,
    columns: Vec<f32>,
}

impl Demo {
    fn noise(&mut self) -> f32 {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1 << 24) as f32
    }

    /// One column on a 20 Hz – 20 kHz log axis: a swept tone with harmonics, a click
    /// every 1.5 s, over a noise floor around −90 dB.
    fn push_column(&mut self) {
        let t = self.generated as f64 / COLUMNS_PER_SECOND;
        let decades = 3.0_f32; // log10(20k / 20)
        let f0_pos = (0.45 + 0.25 * (t * std::f64::consts::TAU / 6.0).sin()) as f32;
        let click = (t % 1.5) < 0.02;
        for row in 0..ROWS {
            let pos = row as f32 / (ROWS - 1) as f32;
            let mut db = -92.0 + 8.0 * self.noise() - 6.0 * pos;
            for k in 1..=8 {
                let hp = f0_pos + (k as f32).log10() / decades;
                let dist = (pos - hp) * ROWS as f32 / 2.5;
                let peak = -10.0 - 7.0 * (k - 1) as f32;
                db = db.max(peak - 3.0 * dist * dist);
            }
            if click {
                db = db.max(-50.0 - 20.0 * pos);
            }
            self.columns.push(db);
        }
        self.generated += 1;
    }
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let due = (self.start.elapsed().as_secs_f64() * COLUMNS_PER_SECOND) as u64;
        self.columns.clear();
        while self.generated < due {
            self.push_column();
        }
        if ui.input(|i| i.key_pressed(egui::Key::C)) {
            spectrogram::clear(&self.rs);
        }
        spectrogram::upload(&self.rs, &self.columns);

        egui::CentralPanel::no_frame()
            .frame(egui::Frame::new().fill(theme::ANALYSIS_BG).inner_margin(16))
            .show(ui, |ui| {
                let full = ui.available_rect_before_wrap();
                let (top, bottom) = full.split_top_bottom_at_y(full.top() + full.height() * 0.62);
                let painter = ui.painter();
                spectrogram::paint(
                    painter,
                    top.shrink2(egui::vec2(0.0, 6.0)),
                    &View {
                        visible_columns: 1125,
                        db_floor: -100.0,
                        db_ceiling: -5.0,
                        palette: Palette::Ice,
                        vertical: false,
                    },
                );
                let small = egui::Rect::from_min_size(
                    bottom.min + egui::vec2(0.0, 6.0),
                    egui::vec2(bottom.width() * 0.45, bottom.height() - 6.0),
                );
                spectrogram::paint(
                    painter,
                    small,
                    &View {
                        visible_columns: 750,
                        db_floor: -100.0,
                        db_ceiling: -5.0,
                        palette: Palette::Magma,
                        vertical: true,
                    },
                );
                // Egui-painted stops next to the palette: their colors must match the GPU ones.
                let legend = egui::Rect::from_min_size(
                    egui::pos2(small.right() + 24.0, small.top()),
                    egui::vec2(bottom.right() - small.right() - 24.0, 18.0),
                );
                for (p, palette) in [Palette::Ice, Palette::Magma, Palette::Gray]
                    .iter()
                    .enumerate()
                {
                    let stops = palette.stops();
                    let w = legend.width() / stops.len() as f32;
                    for (i, c) in stops.iter().enumerate() {
                        let r = egui::Rect::from_min_size(
                            legend.min + egui::vec2(i as f32 * w, p as f32 * 26.0),
                            egui::vec2(w, 18.0),
                        );
                        painter.rect_filled(r, 0.0, *c);
                    }
                }
                painter.text(
                    legend.left_bottom() + egui::vec2(0.0, 70.0),
                    egui::Align2::LEFT_TOP,
                    format!(
                        "{} columns ({:.1} s)",
                        self.generated,
                        self.generated as f64 / COLUMNS_PER_SECOND
                    ),
                    egui::FontId::monospace(12.0),
                    theme::SIGNAL,
                );
            });
        ui.ctx().request_repaint();
    }
}
