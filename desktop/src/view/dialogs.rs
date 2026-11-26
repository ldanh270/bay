use super::theme::{DANGER, MUTED, WHITE, card, field, primary_button};
use super::{Desktop, Page};
use crate::engine::Action;
use eframe::egui::{self, Button, RichText};

pub(super) enum Dialog {
    Pull(String),
    Run {
        image: String,
        name: String,
        command: String,
    },
    Remove {
        name: String,
        action: Option<Action>,
    },
}

impl Desktop {
    pub(super) fn open_run(&mut self, image: String) {
        self.dialog = Some(Dialog::Run {
            image,
            name: String::new(),
            command: String::new(),
        });
    }

    pub(super) fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else {
            return;
        };
        let mut action = None;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::unique("engine_action")).frame(card());
        let response = modal.show(ctx, |ui| {
            ui.set_min_width(390.0);
            match &mut dialog {
                Dialog::Pull(image) => {
                    ui.heading("Pull image");
                    field(ui, "Image reference", image, "alpine:latest");
                    ui.horizontal(|ui| {
                        cancel = ui.button("Cancel").clicked();
                        if primary_button(ui, usable_reference(image), "Pull").clicked() {
                            action = Some(Action::Pull(image.trim().into()));
                        }
                    });
                }
                Dialog::Run {
                    image,
                    name,
                    command,
                } => {
                    ui.heading("Run container");
                    field(ui, "Local image", image, "alpine:latest");
                    field(ui, "Name (optional)", name, "Generated when blank");
                    field(
                        ui,
                        "Shell command (optional)",
                        command,
                        "Uses /bin/sh inside the container",
                    );
                    ui.label(
                        RichText::new("Starts in the background with networking disabled.")
                            .color(MUTED),
                    );
                    ui.horizontal(|ui| {
                        cancel = ui.button("Cancel").clicked();
                        if primary_button(ui, usable_reference(image), "Run").clicked() {
                            action = Some(Action::Run {
                                image: image.trim().into(),
                                name: name.trim().into(),
                                command: command.clone(),
                            });
                        }
                    });
                }
                Dialog::Remove {
                    name,
                    action: removal,
                } => {
                    ui.heading("Remove resource?");
                    ui.label(name.as_str());
                    ui.horizontal(|ui| {
                        cancel = ui.button("Cancel").clicked();
                        let remove = Button::new(RichText::new("Remove").color(WHITE)).fill(DANGER);
                        if ui.add(remove).clicked() {
                            action = removal.take();
                        }
                    });
                }
            }
        });
        if let Some(action) = action {
            if matches!(&action, Action::Run { .. }) {
                self.page = Page::Containers;
                self.search.clear();
            }
            self.dashboard.perform(action);
        } else if !cancel && !response.should_close() {
            self.dialog = Some(dialog);
        }
    }
}

fn usable_reference(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && !value.starts_with('-') && !value.chars().any(char::is_whitespace)
}
