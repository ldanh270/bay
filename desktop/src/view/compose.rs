//! Compose project form and confirmation for removing a stack.

use super::theme::{DANGER, MUTED, WHITE, card, field, primary_button};
use crate::compose::{ComposeOperation, ComposeProject};
use eframe::egui::{self, Button, RichText, Ui};

/// Keeps the selected file and confirmation independent of the engine adapter.
#[derive(Default)]
pub(super) struct ComposeForm {
    file: String,
    name: String,
    pending_down: Option<ComposeProject>,
}

impl ComposeForm {
    /// Displays the project controls and returns an explicitly requested operation.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        ready: bool,
        output: Option<&(ComposeProject, Result<String, String>)>,
    ) -> Option<(ComposeProject, ComposeOperation)> {
        use ComposeOperation as Op;
        let (project, action) = card()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                field(ui, "Compose file", &mut self.file, "/path/to/compose.yaml");
                if cfg!(windows) {
                    ui.label(
                        RichText::new(r"Use a path in the selected WSL distribution. C:\project\compose.yaml becomes /mnt/c/project/compose.yaml.")
                            .color(MUTED),
                    );
                }
                field(
                    ui,
                    "Project name (optional)",
                    &mut self.name,
                    "From the Compose file when blank",
                );
                let project = ComposeProject::new(&self.file, &self.name);
                if !self.file.trim().is_empty()
                    && let Err(error) = project
                {
                    ui.colored_label(DANGER, error);
                }
                let enabled = ready && project.is_ok();
                let mut action = None;
                ui.horizontal_wrapped(|ui| {
                    if primary_button(ui, enabled, "Up").clicked() {
                        action = Some(Op::Up);
                    }
                    for (label, operation) in [
                        ("Build & start", Op::BuildUp),
                        ("Status", Op::Status),
                        ("View logs", Op::Logs),
                        ("Stop", Op::Stop),
                        ("Restart", Op::Restart),
                        ("Down", Op::Down),
                    ] {
                        if ui.add_enabled(enabled, Button::new(label)).clicked() {
                            action = Some(operation);
                        }
                    }
                });
                (project.ok(), action)
            })
            .inner;

        if let (Some(project), Some((owner, result))) = (&project, output)
            && project == owner
        {
            card().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                match result {
                    Err(error) => {
                        ui.label(RichText::new("Compose command failed").strong());
                        ui.colored_label(DANGER, error);
                    }
                    Ok(text) => {
                        ui.label(RichText::new("Compose output").strong());
                        if text.trim().is_empty() {
                            ui.label("Command completed without output.");
                        } else {
                            egui::ScrollArea::both().max_height(340.0).show(ui, |ui| {
                                ui.monospace(text);
                            });
                        }
                    }
                }
            });
        }

        if let (Some(project), Some(action)) = (project, action) {
            if action != Op::Down {
                return Some((project, action));
            }
            self.pending_down = Some(project);
        }
        let pending = self.pending_down.as_ref()?;
        let dialog = egui::Modal::new(egui::Id::unique("compose_down"))
            .frame(card())
            .show(ui.ctx(), |ui| {
                ui.heading("Take down this project?");
                ui.label(pending.file());
                if !pending.name().is_empty() {
                    ui.label(pending.name());
                }
                ui.label("Removes the project's containers and networks. Named volumes are kept.");
                ui.horizontal(|ui| {
                    let cancel = ui.button("Cancel").clicked();
                    let confirm = ui
                        .add_enabled(
                            ready,
                            Button::new(RichText::new("Down").color(WHITE)).fill(DANGER),
                        )
                        .clicked();
                    (cancel, confirm)
                })
                .inner
            });
        if dialog.inner.1 {
            return self.pending_down.take().map(|project| (project, Op::Down));
        }
        if dialog.inner.0 || dialog.should_close() {
            self.pending_down = None;
        }
        None
    }
}
