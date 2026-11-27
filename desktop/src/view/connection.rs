//! Connection form. The shell validates and applies submitted settings.

use super::theme::{DANGER, MUTED, card, field, primary_button};
use crate::engine::Connection;
use eframe::egui::{self, RichText, Ui};

pub(super) fn description(profile: &Connection) -> String {
    let socket = if profile.socket.is_empty() {
        "default Unix socket"
    } else {
        &profile.socket
    };
    if cfg!(windows) {
        let distro = if profile.distro.is_empty() {
            "default WSL distribution"
        } else {
            &profile.distro
        };
        let user = if profile.user.is_empty() {
            "default user"
        } else {
            &profile.user
        };
        format!("{distro} · {user} · {socket}")
    } else {
        socket.to_owned()
    }
}

fn recovery_hint(error: &str) -> &'static str {
    let diagnostic = error.to_lowercase();
    if diagnostic.contains("wsl") || diagnostic.contains("distribution") {
        "Check that WSL 2 is available and the selected distribution is installed and can start."
    } else if diagnostic.contains("permission denied")
        || diagnostic.contains("access is denied")
        || (diagnostic.contains("permission") && diagnostic.contains("socket"))
    {
        "Check the selected user's access to the engine socket and try again."
    } else if diagnostic.contains("not found") || diagnostic.contains("no such file") {
        "Check the rdocker executable, Docker CLI and socket paths in the selected distribution."
    } else if diagnostic.contains("daemon")
        || diagnostic.contains("refused")
        || diagnostic.contains("socket")
    {
        "Start the selected Docker Engine or rdockerd and verify its Unix socket path."
    } else {
        "Check the engine is running, then verify the connection settings and retry."
    }
}

pub(super) fn diagnosis(ui: &mut Ui, error: &str) {
    ui.colored_label(DANGER, super::chrome::error_excerpt(error));
    ui.small(recovery_hint(error));
    if ui.small_button("Copy diagnostics").clicked() {
        ui.ctx().copy_text(error.to_owned());
    }
}

pub(super) fn active_profile(ui: &mut Ui, active: &Connection, installed: Option<&Connection>) {
    card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new("Active profile").strong());
        ui.label(description(active)).on_hover_text("Distribution · user · socket");
        ui.small(format!("rdocker executable: {}", active.client));
        if installed.is_some() && cfg!(windows) {
            ui.small("Keeping rdocker Desktop open holds the managed WSL session. Closing it may stop managed containers.");
        }
    });
}

/// Edits a draft profile and returns true when the user requests a connection.
pub(super) fn form(
    ui: &mut Ui,
    active: &Connection,
    installed: Option<&Connection>,
    draft: &mut Connection,
    busy: bool,
    error: &mut Option<String>,
) -> bool {
    let before = draft.clone();
    card()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("Connect to rdockerd or a Docker Engine Unix socket.").color(MUTED),
            );
            ui.separator();
            ui.add_enabled_ui(!busy, |ui| {
                if cfg!(windows) {
                    field(
                        ui,
                        "WSL distribution (optional)",
                        &mut draft.distro,
                        "rdocker-engine or default when blank",
                    );
                    field(
                        ui,
                        "WSL user (optional)",
                        &mut draft.user,
                        "rdocker or default when blank",
                    );
                    ui.separator();
                }
                field(
                    ui,
                    "rdocker executable",
                    &mut draft.client,
                    "rdocker or an absolute Linux path",
                );
                field(
                    ui,
                    "Docker CLI executable (optional)",
                    &mut draft.docker_cli,
                    "docker on PATH when blank",
                );
                field(
                    ui,
                    "Unix socket (optional)",
                    &mut draft.socket,
                    "/run/rdocker-engine/docker.sock",
                );
            });
            if *draft != before {
                *error = None;
            }
            if let Some(error) = error.as_deref() {
                diagnosis(ui, error);
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let submit = primary_button(ui, !busy, "Apply and connect").clicked();
                if ui
                    .add_enabled(
                        !busy && *draft != *active,
                        egui::Button::new("Reset changes"),
                    )
                    .clicked()
                {
                    *draft = active.clone();
                    *error = None;
                }
                if let Some(setup) = installed
                    && ui
                        .add_enabled(
                            !busy && *draft != *setup,
                            egui::Button::new("Use setup defaults"),
                        )
                        .clicked()
                {
                    *draft = setup.clone();
                    *error = None;
                }
                submit
            })
            .inner
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_guidance_matches_the_relevant_boundary() {
        assert!(recovery_hint("Wsl/E_ACCESSDENIED").contains("WSL 2"));
        assert!(recovery_hint("Permission denied: unix socket").contains("user"));
        assert!(recovery_hint("Cannot connect to the Docker daemon").contains("Docker Engine"));
    }
}
