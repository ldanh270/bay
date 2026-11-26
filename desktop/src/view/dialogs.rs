//! Pull, run and removal dialogs. They submit typed actions without invoking
//! the engine directly.

use super::theme::{DANGER, MUTED, WHITE, card, field, primary_button};
use crate::engine::Action;
use eframe::egui::{self, Align, Button, Layout, RichText};

/// Draft or confirmation state for a modal resource operation.
pub(super) enum Dialog {
    Pull(String),
    Run {
        image: String,
        name: String,
        command: String,
    },
    Remove {
        name: String,
        action: Action,
    },
}

/// Outcome after rendering a dialog for the current frame.
pub(super) enum DialogResult {
    Open(Dialog),
    Submitted(Action),
    Closed,
}

impl Dialog {
    /// Opens the run form with a local image reference prefilled when available.
    pub(super) fn run(image: String) -> Self {
        Self::Run {
            image,
            name: String::new(),
            command: String::new(),
        }
    }

    /// Updates the draft and emits an action only after valid form submission.
    pub(super) fn show(mut self, ctx: &egui::Context) -> DialogResult {
        let response = egui::Modal::new(egui::Id::unique("engine_action"))
            .frame(card())
            .show(ctx, |ui| {
                ui.set_width(390.0);
                let (title, submit) = match &self {
                    Self::Pull(_) => ("Pull image", "Pull"),
                    Self::Run { .. } => ("Run container", "Run"),
                    Self::Remove { .. } => ("Remove resource?", "Remove"),
                };
                ui.heading(title);
                let valid = match &mut self {
                    Self::Pull(image) => {
                        field(ui, "Image reference", image, "alpine:latest");
                        usable_reference(image)
                    }
                    Self::Run {
                        image,
                        name,
                        command,
                    } => {
                        field(ui, "Local image", image, "alpine:latest");
                        field(ui, "Name (optional)", name, "Generated when blank");
                        field(
                            ui,
                            "Shell command (optional)",
                            command,
                            "Uses /bin/sh inside the container",
                        );
                        ui.label(
                            RichText::new("Runs in the background with networking disabled.")
                                .color(MUTED),
                        );
                        usable_reference(image)
                    }
                    Self::Remove { name, .. } => {
                        ui.label(name.as_str());
                        true
                    }
                };
                ui.separator();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let submit = if matches!(&self, Self::Remove { .. }) {
                        ui.add(Button::new(RichText::new(submit).color(WHITE)).fill(DANGER))
                            .clicked()
                    } else {
                        primary_button(ui, valid, submit).clicked()
                    };
                    (submit, ui.button("Cancel").clicked())
                })
                .inner
            });
        if response.inner.0 {
            DialogResult::Submitted(match self {
                Self::Pull(image) => Action::Pull(image.trim().into()),
                Self::Run {
                    image,
                    name,
                    command,
                } => Action::Run {
                    image: image.trim().into(),
                    name: name.trim().into(),
                    command,
                },
                Self::Remove { action, .. } => action,
            })
        } else if response.inner.1 || response.should_close() {
            DialogResult::Closed
        } else {
            DialogResult::Open(self)
        }
    }
}

fn usable_reference(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && !value.starts_with('-') && !value.chars().any(char::is_whitespace)
}
