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
    Submitted(Action, Option<Dialog>),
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
    pub(super) fn show(
        mut self,
        ctx: &egui::Context,
        busy: bool,
        error: Option<&str>,
    ) -> DialogResult {
        let response = egui::Modal::new(egui::Id::unique("engine_action"))
            .frame(card())
            .show(ctx, |ui| {
                ui.set_width(390.0);
                let (title, submit) = match &self {
                    Self::Pull(_) => ("Pull image", "Pull"),
                    Self::Run { .. } => ("Run container", "Run"),
                    Self::Remove { action: Action::RemoveImage(_), .. } => ("Remove image reference?", "Remove"),
                    Self::Remove { .. } => ("Remove container?", "Remove"),
                };
                ui.heading(title);
                let valid = ui.add_enabled_ui(!busy, |ui| match &mut self {
                    Self::Pull(image) => {
                        field(ui, "Image reference", image, "alpine:latest");
                        validate_reference(ui, image)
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
                        validate_reference(ui, image)
                    }
                    Self::Remove { name, action } => {
                        ui.label(name.as_str());
                        ui.label(match action {
                            Action::RemoveImage(_) => "Removes this image reference from the active engine.",
                            _ => "Removes this container and its writable layer from the active engine.",
                        });
                        true
                    }
                }).inner;
                if busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Waiting for the engine…");
                    });
                }
                if let Some(error) = error {
                    ui.colored_label(DANGER, error);
                }
                ui.separator();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let submit = if matches!(&self, Self::Remove { .. }) {
                        ui.add(Button::new(RichText::new(submit).color(WHITE)).fill(DANGER))
                            .clicked()
                    } else {
                        primary_button(ui, valid && !busy, submit).clicked()
                    };
                    (submit, ui.add_enabled(!busy, Button::new("Cancel")).clicked())
                })
                .inner
            });
        if busy {
            return DialogResult::Open(self);
        }
        if response.inner.0 {
            let action = match self {
                Self::Pull(ref image) => Action::Pull(image.trim().into()),
                Self::Run {
                    ref image,
                    ref name,
                    ref command,
                } => Action::Run {
                    image: image.trim().into(),
                    name: name.trim().into(),
                    command: command.clone(),
                },
                Self::Remove { action, .. } => return DialogResult::Submitted(action, None),
            };
            return DialogResult::Submitted(action, Some(self));
        }
        let clicked_outside = response.backdrop_response.clicked();
        let close = response.inner.1
            || ((!clicked_outside || matches!(&self, Self::Remove { .. }))
                && response.should_close());
        if close {
            DialogResult::Closed
        } else {
            DialogResult::Open(self)
        }
    }
}

fn validate_reference(ui: &mut egui::Ui, value: &str) -> bool {
    let value = value.trim();
    if value.starts_with('-') || value.chars().any(char::is_whitespace) {
        ui.colored_label(
            DANGER,
            "An image reference cannot start with a dash or contain spaces.",
        );
        return false;
    }
    !value.is_empty()
}
