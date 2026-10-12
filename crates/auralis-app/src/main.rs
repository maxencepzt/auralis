#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod engine;
mod recorder;
mod render;
mod screens;
mod settings;
mod theme;
mod widgets;

use eframe::egui;
use tracing_subscriber::EnvFilter;

fn main() -> eframe::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,wgpu=warn,naga=warn".into()),
        )
        .init();

    let settings = settings::load();
    let size = settings.window_size.unwrap_or([1360.0, 840.0]);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Auralis")
            .with_inner_size(size)
            .with_min_inner_size([960.0, 600.0])
            .with_icon(egui::IconData {
                rgba: include_bytes!("../assets/icon-256.rgba").to_vec(),
                width: 256,
                height: 256,
            }),
        renderer: eframe::Renderer::Wgpu,
        // One queued frame instead of two: a frame less between sound and screen.
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            surface: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
            ..Default::default()
        },
        ..Default::default()
    };
    eframe::run_native(
        "Auralis",
        options,
        Box::new(|cc| Ok(Box::new(app::AuralisApp::new(cc, settings)?))),
    )
}
