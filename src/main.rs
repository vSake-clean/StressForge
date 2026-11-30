// egui przyjmuje promienie zaokrągleń jako f32 – literały zmiennoprzecinkowe są tu celowo f32.
#![allow(float_literal_f32_fallback)]

mod app;
mod fem;
mod mesh;
mod render;
mod scene;
mod sculpt;
mod theme;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("StressForge")
            .with_inner_size([1500.0, 920.0])
            .with_min_inner_size([900.0, 600.0])
            .with_drag_and_drop(true),
        depth_buffer: 24,
        multisampling: 4,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("StressForge", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
