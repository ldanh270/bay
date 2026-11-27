//! Connection form. The shell validates and applies submitted settings.

use super::theme::{DANGER, MUTED, card, field, primary_button};
use crate::engine::Connection;
use eframe::egui::{RichText, Ui};

/// Edits a draft profile and returns true when the user requests a connection.
pub(super) fn form(
    ui: &mut Ui,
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
                        "Default distribution when blank",
                    );
                    field(
                        ui,
                        "WSL user (optional)",
                        &mut draft.user,
                        "Default user when blank",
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
                    "/run/user/1000/rdocker.sock",
                );
            });
            if *draft != before {
                *error = None;
            }
            if let Some(error) = error.as_deref() {
                ui.colored_label(DANGER, error);
            }
            ui.add_space(4.0);
            primary_button(ui, !busy, "Apply and connect").clicked()
        })
        .inner
}
