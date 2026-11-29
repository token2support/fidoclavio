// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bitlocker;
mod config;
mod crypto;
mod fido;
mod keyops;
mod monitor;
mod settings;
mod theme;
mod tray;
mod win;

use std::sync::Arc;

fn main() -> eframe::Result {
    // Only one FidoClavio at a time (tray + background watcher).
    if !win::single_instance() {
        return Ok(());
    }
    // "--tray": started with Windows — stay hidden in the tray.
    let start_hidden = std::env::args().any(|a| a == "--tray");

    let icon = eframe::egui::IconData {
        rgba: tray::icon_rgba(64),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(win::WINDOW_TITLE)
            .with_inner_size([900.0, 600.0])
            .with_min_inner_size([720.0, 460.0])
            .with_icon(Arc::new(icon))
            .with_visible(!start_hidden),
        ..Default::default()
    };
    eframe::run_native(
        "FidoClavio",
        options,
        Box::new(move |cc| Ok(Box::new(app::FidoApp::new(cc, start_hidden)))),
    )
}
