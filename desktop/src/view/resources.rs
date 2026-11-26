use super::Desktop;
use super::dialogs::Dialog;
use super::theme::{GREEN, INK, MUTED, SIDE_TEXT, card, status};
use crate::engine::Action;
use eframe::egui::{self, Button, Frame, Label, RichText, TextEdit, Ui};

impl Desktop {
    pub(super) fn container_page(&mut self, ui: &mut Ui, ready: bool) {
        let mut selected = None;
        let snapshot = self.dashboard.snapshot.as_ref().expect("connected");
        if !snapshot
            .containers
            .iter()
            .any(|item| self.selected.as_ref() == Some(&item.id))
        {
            self.selected = snapshot.containers.first().map(|item| item.id.clone());
        }
        let running = snapshot
            .containers
            .iter()
            .filter(|container| container.is_running())
            .count();
        toolbar(
            ui,
            format!("{running} running  /  {} total", snapshot.containers.len()),
            &mut self.search,
            "Filter containers",
        );
        let filter = self.search.trim().to_lowercase();
        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.columns(3, |columns| {
                column_title(&mut columns[0], "Container");
                column_title(&mut columns[1], "Image");
                column_title(&mut columns[2], "State");
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("container_rows")
                .max_height(270.0)
                .show(ui, |ui| {
                    let mut matched = false;
                    for container in &snapshot.containers {
                        if !matches_filter(
                            &filter,
                            [&container.names, &container.image, &container.state],
                        ) {
                            continue;
                        }
                        matched = true;
                        ui.columns(3, |columns| {
                            let is_selected = self.selected.as_ref() == Some(&container.id);
                            let name = &container.names;
                            if columns[0]
                                .add(
                                    Button::selectable(is_selected, RichText::new(name).strong())
                                        .wrap_mode(egui::TextWrapMode::Truncate),
                                )
                                .clicked()
                            {
                                selected = Some(container.id.clone());
                            }
                            cell(&mut columns[1], &container.image);
                            let color = if container.is_running() { GREEN } else { MUTED };
                            status(&mut columns[2], &container.state, color);
                        });
                        ui.separator();
                    }
                    if !matched {
                        let message = if snapshot.containers.is_empty() {
                            "No containers yet."
                        } else {
                            "No containers match this filter."
                        };
                        ui.label(RichText::new(message).color(MUTED));
                    }
                });
        });
        if let Some(id) = selected {
            self.selected = Some(id);
        }
        if let Some(container) = snapshot
            .containers
            .iter()
            .find(|item| self.selected.as_ref() == Some(&item.id))
        {
            let id = container.id.clone();
            let name = container.names.clone();
            let running = container.is_running();
            ui.add_space(18.0);
            card().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&name).strong().size(18.0));
                    ui.label(
                        RichText::new(id.chars().take(12).collect::<String>())
                            .monospace()
                            .color(MUTED),
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(ready && !running, Button::new("Start"))
                        .clicked()
                    {
                        self.dashboard.perform(Action::Start(id.clone()));
                    }
                    if ui
                        .add_enabled(ready && running, Button::new("Stop"))
                        .clicked()
                    {
                        self.dashboard.perform(Action::Stop(id.clone()));
                    }
                    if ui.add_enabled(ready, Button::new("Restart")).clicked() {
                        self.dashboard.perform(Action::Restart(id.clone()));
                    }
                    if ui.add_enabled(ready, Button::new("Read logs")).clicked() {
                        self.dashboard.read_logs(id.clone());
                    }
                    if ui
                        .add_enabled(ready && !running, Button::new("Remove"))
                        .clicked()
                    {
                        self.dialog = Some(Dialog::Remove {
                            name,
                            action: Some(Action::RemoveContainer(id.clone())),
                        });
                    }
                });
                if let Some((log_id, text)) = self
                    .dashboard
                    .logs
                    .as_ref()
                    .filter(|(log_id, _)| log_id == &id)
                {
                    Frame::new()
                        .fill(INK)
                        .corner_radius(6)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            egui::ScrollArea::both()
                                .id_salt(("logs", log_id))
                                .max_height(200.0)
                                .show(ui, |ui| {
                                    let text = if text.is_empty() {
                                        "No log output."
                                    } else {
                                        text.as_str()
                                    };
                                    ui.add(
                                        Label::new(
                                            RichText::new(text).monospace().color(SIDE_TEXT),
                                        )
                                        .selectable(true),
                                    );
                                });
                        });
                }
            });
        }
    }

    pub(super) fn image_page(&mut self, ui: &mut Ui, ready: bool) {
        let snapshot = self.dashboard.snapshot.as_ref().expect("connected");
        toolbar(
            ui,
            format!("{} image references", snapshot.images.len()),
            &mut self.search,
            "Filter images",
        );
        let filter = self.search.trim().to_lowercase();
        let mut dialog = None;
        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.columns(3, |columns| {
                column_title(&mut columns[0], "Repository and tag");
                column_title(&mut columns[1], "Size");
                column_title(&mut columns[2], "Actions");
            });
            ui.separator();
            let mut matched = false;
            for image in &snapshot.images {
                let reference = image.reference();
                if !matches_filter(&filter, [&image.repository, &image.tag, &image.digest])
                    && !reference
                        .as_ref()
                        .is_some_and(|name| name.to_lowercase().contains(&filter))
                {
                    continue;
                }
                matched = true;
                ui.columns(3, |columns| {
                    cell(
                        &mut columns[0],
                        reference.as_deref().unwrap_or(&image.repository),
                    );
                    cell(&mut columns[1], &image.size);
                    columns[2].horizontal_wrapped(|ui| {
                        if let Some(reference) = reference {
                            if ui.add_enabled(ready, Button::new("Run")).clicked() {
                                dialog = Some(Dialog::Run {
                                    image: reference.clone(),
                                    name: String::new(),
                                    command: String::new(),
                                });
                            }
                            if ui.add_enabled(ready, Button::new("Remove")).clicked() {
                                dialog = Some(Dialog::Remove {
                                    name: reference.clone(),
                                    action: Some(Action::RemoveImage(reference)),
                                });
                            }
                        }
                    });
                });
                ui.separator();
            }
            if !matched {
                ui.label(
                    RichText::new(if snapshot.images.is_empty() {
                        "No images yet."
                    } else {
                        "No images match this filter."
                    })
                    .color(MUTED),
                );
            }
        });
        if dialog.is_some() {
            self.dialog = dialog;
        }
    }
}

fn column_title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).strong().color(MUTED));
}

fn cell(ui: &mut Ui, text: &str) {
    ui.add(Label::new(text).truncate()).on_hover_text(text);
}

fn toolbar(ui: &mut Ui, summary: String, search: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(summary).color(MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                TextEdit::singleline(search)
                    .desired_width(205.0)
                    .hint_text(hint),
            );
        });
    });
    ui.add_space(7.0);
}

fn matches_filter(filter: &str, fields: [&String; 3]) -> bool {
    filter.is_empty()
        || fields
            .iter()
            .any(|field| field.to_lowercase().contains(filter))
}
