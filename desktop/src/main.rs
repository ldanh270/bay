//! Native desktop frontend for an existing rdocker engine.
//!
//! The entry point chooses the engine adapter and starts the application. The
//! headless `--check` path uses the same adapter as the desktop window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod cli;
mod compose;
mod engine;
mod process;
mod view;

use eframe::egui;
use engine::{Connection, EngineClient};
use std::sync::Arc;

fn main() -> eframe::Result {
    let connection = match std::env::var("RDOCKER_DESKTOP_CONNECTION") {
        Ok(json) => Some(
            serde_json::from_str::<Connection>(&json).unwrap_or_else(|error| {
                eprintln!("Invalid RDOCKER_DESKTOP_CONNECTION: {error}");
                std::process::exit(2);
            }),
        ),
        Err(_) => None,
    };
    if std::env::args().nth(1).as_deref() == Some("--check") {
        match cli::CliEngine::new(connection.unwrap_or_default()).snapshot() {
            Ok(snapshot) => println!(
                "Engine {}: {} containers, {} image references",
                snapshot.version,
                snapshot.containers.len(),
                snapshot.images.len()
            ),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1150.0, 730.0])
            .with_min_inner_size([800.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native(
        "rdocker Desktop",
        options,
        Box::new(move |context| {
            Ok(Box::new(view::Desktop::new(
                context,
                connection,
                |profile| Arc::new(cli::CliEngine::new(profile)),
            )))
        }),
    )
}
