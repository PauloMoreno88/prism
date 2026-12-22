#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod clickup;
mod config;
mod github;
mod home;
mod hub;
mod links;
mod model;
mod platform;
mod reminders;
mod review;
mod toast;
mod worker;
mod youtube;

use std::sync::mpsc;

fn main() -> eframe::Result {
    // ring: deprecated only for lacking post-quantum KX; chosen over aws-lc-rs to avoid a heavy C build.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    // Another instance was found and brought to front.
    let Some(_instance) = platform::ensure_single_instance() else {
        return Ok(());
    };

    // The taskbar button that launched us: captured now, before the mouse moves away.
    let anchor = platform::cursor_pos();
    let config = config::Config::load();
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (ev_tx, ev_rx) = mpsc::channel();

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(platform::WINDOW_TITLE)
            .with_inner_size(app::PANEL_SIZE)
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(true)
            // Transparent corners around the rounded panel the app paints.
            .with_transparent(true)
            .with_icon(std::sync::Arc::new(eframe::egui::IconData {
                rgba: include_bytes!("../assets/icons/icon_64.rgba").to_vec(),
                width: 64,
                height: 64,
            })),
        ..Default::default()
    };

    eframe::run_native(
        platform::WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            worker::spawn(config.clone(), cmd_rx, ev_tx, move || ctx.request_repaint());
            Ok(Box::new(app::GhApp::new(cc, config, cmd_tx, ev_rx, anchor)))
        }),
    )
}
