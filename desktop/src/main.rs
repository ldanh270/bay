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
use std::path::Path;
use std::sync::Arc;

fn installed_profile(executable: &Path) -> Option<Connection> {
    let file = executable.with_file_name("rdocker-desktop.connection.json");
    let bytes = std::fs::read(file).ok()?;
    let profile: Connection = serde_json::from_slice(&bytes).ok()?;
    profile.validate().ok()?;
    Some(profile)
}

fn managed_profile() -> Option<Connection> {
    let beside_executable = std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(installed_profile);
    beside_executable.or_else(|| {
        if !cfg!(windows) {
            return None;
        }
        let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        installed_profile(&local.join("Programs/rdocker Desktop Native/rdocker-desktop.exe"))
    })
}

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
    let installed = managed_profile();
    #[cfg(windows)]
    let _managed_session = installed
        .as_ref()
        .filter(|profile| {
            connection
                .as_ref()
                .is_none_or(|selected| selected == *profile)
        })
        .and_then(|profile| cli::hold_wsl_session(profile).ok());
    if std::env::args().nth(1).as_deref() == Some("--check") {
        match cli::CliEngine::new(connection.or(installed).unwrap_or_default()).snapshot() {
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
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1150.0, 730.0])
        .with_min_inner_size([800.0, 540.0]);
    if cfg!(windows)
        && installed
            .as_ref()
            .is_some_and(|profile| profile.distro.starts_with("rdocker-native"))
    {
        viewport = viewport.with_app_id("rdocker Desktop Native");
    }
    let options = eframe::NativeOptions {
        viewport,
        persistence_path: std::env::var_os("RDOCKER_DESKTOP_STORAGE")
            .filter(|path| !path.is_empty())
            .map(std::path::PathBuf::from),
        ..Default::default()
    };
    eframe::run_native(
        "rdocker Desktop",
        options,
        Box::new(move |context| {
            Ok(Box::new(view::Desktop::new(
                context,
                connection,
                installed,
                |profile| Arc::new(cli::CliEngine::new(profile)),
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_profile_is_read_beside_the_executable() {
        let directory =
            std::env::temp_dir().join(format!("rdocker-profile-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("rdocker-desktop.connection.json"), r#"{"distro":"rdocker-native","client":"/usr/local/bin/rdocker","socket":"/run/rdocker-native/rdocker.sock"}"#).unwrap();

        let profile = installed_profile(&directory.join("rdocker-desktop.exe")).unwrap();
        std::fs::remove_file(directory.join("rdocker-desktop.connection.json")).unwrap();
        std::fs::remove_dir(directory).unwrap();

        assert_eq!(profile.distro, "rdocker-native");
        assert_eq!(profile.socket, "/run/rdocker-native/rdocker.sock");
    }
}
