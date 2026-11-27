//! Pull, run and removal dialogs. They submit typed actions without invoking
//! the engine directly.

use super::chrome::error_excerpt;
use super::resources::matches_query;
use super::theme::{DANGER, MUTED, WHITE, card, copy_button, field, identifier, primary_button};
use crate::engine::{Action, Connection, Image};
use eframe::egui::{self, Align, Button, Layout, RichText, Ui};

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
        id: String,
        action: Action,
    },
}

/// Outcome after rendering a dialog for the current frame.
pub(super) enum DialogResult {
    Open(Dialog),
    Submitted(Action, Option<Dialog>),
    OpenPull(Dialog),
    OpenCompose,
    Background(Dialog),
    StopCommand(Dialog),
    Closed,
}

pub(super) struct DialogEnvironment<'a> {
    pub images: &'a [Image],
    pub connection: &'a Connection,
    pub target_label: &'a str,
    pub progress: Option<&'a str>,
    pub can_cancel: bool,
}

#[derive(Default)]
enum DialogIntent {
    #[default]
    None,
    Submit,
    Cancel,
    Pull,
    Compose,
    Background,
    StopCommand,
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
        environment: DialogEnvironment<'_>,
    ) -> DialogResult {
        let DialogEnvironment {
            images,
            connection,
            target_label,
            progress,
            can_cancel,
        } = environment;
        let (kind, title, submit) = match &self {
            Self::Pull(_) => ("pull", "Pull image", "Pull"),
            Self::Run { .. } => ("run", "Run container", "Run"),
            Self::Remove { action, .. } => match action {
                Action::RemoveImage(_) => ("remove_image", "Remove image reference?", "Remove"),
                Action::RemoveUntaggedImage(_) => {
                    ("remove_untagged", "Remove untagged image?", "Remove")
                }
                _ => ("remove_container", "Remove container?", "Remove"),
            },
        };
        let modal_id = egui::Id::unique(("engine_action", kind));
        let focus_id = modal_id.with("last_frame");
        let current = ctx.cumulative_frame_nr();
        let initialize = ctx.data_mut(|data| {
            let previous = data.get_temp::<u64>(focus_id);
            data.insert_temp(focus_id, current);
            previous.is_none_or(|previous| current.saturating_sub(previous) > 1)
        });
        let remove = matches!(&self, Self::Remove { .. });
        let response = egui::Modal::new(modal_id).frame(card()).show(ctx, |ui| {
            ui.set_width(402.0_f32.min(ctx.content_rect().width() - 44.0));
            ui.heading(title);
            let mut intent = DialogIntent::None;
            let (valid, enter) = egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 146.0).max(110.0))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let state = ui
                        .add_enabled_ui(!busy, |ui| match &mut self {
                            Self::Pull(image) => {
                                let input = field(ui, "Image reference", image, "alpine:latest");
                                if initialize && !busy {
                                    input.request_focus();
                                }
                                let valid = field_validation(ui, validate_reference(image));
                                (valid, enter_in(ui, &input))
                            }
                            Self::Run {
                                image,
                                name,
                                command,
                            } => run_form(
                                ui,
                                images,
                                image,
                                name,
                                command,
                                initialize && !busy,
                                &mut intent,
                            ),
                            Self::Remove { name, id, action } => {
                                let label = if remove_container(action) { "Name" } else { "Reference" };
                                if name != id {
                                    identifier(ui, label, name);
                                }
                                if !id.is_empty() {
                                    identifier(ui, "ID", id);
                                }
                                ui.label(match action {
                                    Action::RemoveImage(_) => "Removes the selected reference. If it is the last reference, the engine may also remove the image.",
                                    Action::RemoveUntaggedImage(_) => "Removes the untagged image by its full ID. The engine can reject removal if another resource uses it.",
                                    _ => "Permanently removes this container and its writable layer.",
                                });
                                identifier(ui, "Engine", target_label);
                                if !connection.user.is_empty() {
                                    identifier(ui, "User", &connection.user);
                                }
                                let socket = if connection.socket.is_empty() {
                                    "Engine default"
                                } else {
                                    &connection.socket
                                };
                                identifier(ui, "Socket", socket);
                                (true, false)
                            }
                        })
                        .inner;
                    if let Some(error) = error {
                        ui.label(RichText::new("Engine error").color(DANGER).strong());
                        ui.colored_label(DANGER, error_excerpt(error));
                        copy_button(ui, "Copy error", error);
                    }
                    if busy {
                        ui.horizontal_top(|ui| {
                            ui.spinner();
                            ui.label(progress.unwrap_or("Waiting for the engine…"));
                        });
                    }
                    state
                })
                .inner;
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    if !remove && ui.button("Continue in background").clicked() {
                        intent = DialogIntent::Background;
                    }
                    if can_cancel && super::chrome::stop_command_button(ui) {
                        intent = DialogIntent::StopCommand;
                    }
                    return;
                }
                let submit = if remove {
                    ui.add(Button::new(RichText::new(submit).color(WHITE)).fill(DANGER))
                        .clicked()
                } else {
                    primary_button(ui, valid, submit).clicked()
                };
                let cancel = ui.button(if self.is_dirty() { "Discard draft" } else { "Cancel" });
                if initialize && remove {
                    cancel.request_focus();
                }
                if submit || (valid && enter) {
                    intent = DialogIntent::Submit;
                } else if cancel.clicked() {
                    intent = DialogIntent::Cancel;
                }
            });
            intent
        });
        let close = response.should_close() && !self.is_dirty();
        let result = match response.inner {
            DialogIntent::Submit => {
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
                    Self::Remove { action, .. } => {
                        ctx.data_mut(|data| data.remove::<u64>(focus_id));
                        return DialogResult::Submitted(action, None);
                    }
                };
                return DialogResult::Submitted(action, Some(self));
            }
            DialogIntent::Cancel => DialogResult::Closed,
            DialogIntent::Pull => DialogResult::OpenPull(self),
            DialogIntent::Compose => DialogResult::OpenCompose,
            DialogIntent::Background => DialogResult::Background(self),
            DialogIntent::StopCommand => return DialogResult::StopCommand(self),
            DialogIntent::None if !busy && close => DialogResult::Closed,
            DialogIntent::None => return DialogResult::Open(self),
        };
        ctx.data_mut(|data| data.remove::<u64>(focus_id));
        result
    }

    fn is_dirty(&self) -> bool {
        match self {
            Self::Pull(image) => !image.is_empty(),
            Self::Run {
                image,
                name,
                command,
            } => !(image.is_empty() && name.is_empty() && command.is_empty()),
            Self::Remove { .. } => false,
        }
    }
}

fn remove_container(action: &Action) -> bool {
    matches!(action, Action::RemoveContainer(_))
}

fn run_form(
    ui: &mut Ui,
    images: &[Image],
    image: &mut String,
    name: &mut String,
    command: &mut String,
    initialize: bool,
    intent: &mut DialogIntent,
) -> (bool, bool) {
    let input = field(
        ui,
        "Local image",
        image,
        "Search local images by reference or ID",
    );
    let choices: Vec<_> = images
        .iter()
        .filter_map(|item| item.local_reference().map(|reference| (item, reference)))
        .collect();
    let mut selected = choices
        .iter()
        .any(|(_, reference)| reference == image.trim());
    if !selected {
        if initialize {
            input.request_focus();
        }
        let query = image.trim().to_ascii_lowercase();
        let matching: Vec<_> = choices
            .iter()
            .filter(|(item, reference)| {
                matches_query(&query, [reference.as_str(), &item.id, &item.digest])
            })
            .collect();
        if choices.is_empty() {
            ui.label(RichText::new("No runnable local images are available.").color(MUTED));
        } else if matching.is_empty() {
            ui.colored_label(DANGER, "No local image matches this search.");
        } else {
            ui.label(RichText::new("Choose a local image.").color(MUTED));
            egui::ScrollArea::vertical()
                .id_salt("local_images")
                .max_height(96.0)
                .auto_shrink([false, true])
                .show_rows(ui, 22.0, matching.len(), |ui, indices| {
                    for idx in indices {
                        let (item, reference) = matching[idx];
                        let title = if item.reference().is_none() {
                            format!("Untagged · {reference}")
                        } else {
                            reference.clone()
                        };
                        if ui
                            .add(Button::new(title).wrap_mode(egui::TextWrapMode::Truncate))
                            .on_hover_text(reference)
                            .clicked()
                        {
                            image.clone_from(reference);
                            selected = true;
                        }
                    }
                });
        }
        if ui.link("Pull an image").clicked() {
            *intent = DialogIntent::Pull;
        }
    }
    let name_input = field(ui, "Name (optional)", name, "Generated when blank");
    if initialize && selected {
        name_input.request_focus();
    }
    let valid_name = field_validation(ui, validate_name(name));
    let command_input = field(
        ui,
        "Shell command (optional)",
        command,
        "Keep the image defaults",
    );
    ui.label(RichText::new("A shell command replaces the image entrypoint with /bin/sh and requires that shell in the image.").color(MUTED));
    ui.label(
        RichText::new("Run starts a background container with networking disabled.").color(MUTED),
    );
    if ui
        .link("Open Compose for networking or published ports")
        .clicked()
    {
        *intent = DialogIntent::Compose;
    }
    let enter = enter_in(ui, &input) || enter_in(ui, &name_input) || enter_in(ui, &command_input);
    (selected && valid_name, enter)
}

fn enter_in(ui: &Ui, input: &egui::Response) -> bool {
    input.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
}

fn field_validation(ui: &mut Ui, validation: Result<(), &'static str>) -> bool {
    if let Err(message) = validation {
        ui.colored_label(DANGER, message);
        false
    } else {
        true
    }
}

fn validate_name(value: &str) -> Result<(), &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(());
    }
    let mut bytes = value.bytes();
    if bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
    {
        Ok(())
    } else {
        Err(
            "Start with a letter or number. Use only letters, numbers, periods, underscores and hyphens.",
        )
    }
}

fn validate_reference(value: &str) -> Result<(), &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Err("Enter an image reference.");
    }
    if value.chars().any(char::is_whitespace) {
        return Err("An image reference cannot contain spaces.");
    }
    let (name, digest) = value
        .split_once('@')
        .map_or((value, None), |(name, digest)| (name, Some(digest)));
    if digest.is_some_and(|digest| !valid_digest(digest)) {
        return Err(
            "Use a complete digest such as sha256 followed by a colon and 64 hexadecimal digits.",
        );
    }
    let (path, tail) = name.rsplit_once('/').unwrap_or(("", name));
    let (repository, tag) = tail
        .split_once(':')
        .map_or((tail, None), |(repo, tag)| (repo, Some(tag)));
    if tag.is_some_and(|tag| !valid_tag(tag)) {
        return Err(
            "Use a tag of up to 128 letters, numbers, underscores, periods or hyphens. Start with a letter, number or underscore.",
        );
    }
    let mut components = path.split('/');
    let first = components.next().unwrap_or_default();
    let valid_path = if path.is_empty() {
        !name.starts_with('/')
    } else if first.contains(['.', ':']) || first == "localhost" {
        valid_registry(first) && components.all(valid_repository_component)
    } else {
        valid_repository_component(first) && components.all(valid_repository_component)
    };
    let name_len = tag.map_or(name.len(), |tag| name.len() - tag.len() - 1);
    if name_len > 255 || !valid_path || !valid_repository_component(repository) {
        return Err(
            "Use a lowercase repository name, such as alpine or registry.example.com/team/app.",
        );
    }
    Ok(())
}

fn valid_digest(digest: &str) -> bool {
    let Some((algorithm, encoded)) = digest.split_once(':') else {
        return false;
    };
    let expected_len = match algorithm {
        "sha256" => 64,
        "sha384" => 96,
        "sha512" => 128,
        _ => return false,
    };
    encoded.len() == expected_len
        && encoded
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_tag(tag: &str) -> bool {
    let mut bytes = tag.bytes();
    tag.len() <= 128
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

fn valid_registry(value: &str) -> bool {
    let (host, port) = if let Some(ipv6) = value.strip_prefix('[') {
        let Some((address, rest)) = ipv6.split_once(']') else {
            return false;
        };
        if address.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        return rest.is_empty() || rest.strip_prefix(':').is_some_and(valid_port);
    } else {
        value
            .rsplit_once(':')
            .map_or((value, None), |(host, port)| (host, Some(port)))
    };
    port.is_none_or(valid_port)
        && host.split('.').all(|part| {
            part.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && part
                    .as_bytes()
                    .last()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn valid_port(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn valid_repository_component(value: &str) -> bool {
    let is_name_byte = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let mut name = value.as_bytes();
    while !name.is_empty() {
        let end = name
            .iter()
            .position(|&byte| !is_name_byte(byte))
            .unwrap_or(name.len());
        if end == 0 {
            return false;
        }
        let separator = &name[end..];
        name = match separator {
            [] => return true,
            [b'_', b'_', rest @ ..] => rest,
            [b'_' | b'.', rest @ ..] => rest,
            [b'-', ..] => {
                let dashes = separator.iter().take_while(|&&byte| byte == b'-').count();
                &separator[dashes..]
            }
            _ => return false,
        };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_required_references_from_syntax_errors() {
        assert_eq!(validate_reference(""), Err("Enter an image reference."));
        for value in [
            "repo image",
            "example//app",
            "TEAM/app",
            "app:",
            "app@sha256:12",
            "a:::b",
            "/app",
            "app/",
            "app._test",
        ] {
            assert!(validate_reference(value).is_err(), "{value}");
        }
        for value in [
            "alpine",
            "alpine:3.20",
            "registry.example:5000/team/app:Debug",
            "a__b/c---d",
            "[::1]:5000/team/app",
        ] {
            assert!(validate_reference(value).is_ok(), "{value}");
        }
        assert!(validate_reference(&format!("alpine@sha256:{}", "a".repeat(64))).is_ok());
    }

    #[test]
    fn names_accept_blank_or_docker_name_syntax() {
        for value in ["", " demo ", "svc_1.0-test"] {
            assert!(validate_name(value).is_ok(), "{value}");
        }
        for value in ["demo test", "-demo", "tést", "a/b"] {
            assert!(validate_name(value).is_err(), "{value}");
        }
    }
}
