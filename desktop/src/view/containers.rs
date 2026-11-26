//! Scrollable container inventory with a responsive inspector and log output.

use super::resources::{ROW_HEIGHT, ResourceEvent, empty, header, matches_query, table, toolbar};
use super::theme::{DANGER, GREEN, INK, MUTED, SIDE_TEXT, card, cell, primary_button, status};
use crate::engine::{Action, Container};
use eframe::egui::{self, Align, Button, Frame, Label, Layout, RichText, Ui, vec2};
use egui_extras::Column;

const INSPECTOR_WIDTH: f32 = 300.0;
const SPLIT_AT: f32 = 850.0;

/// Draws the current container list and the inspector for the selected ID.
pub(super) fn page(
    ui: &mut Ui,
    containers: &[Container],
    search: &mut String,
    selected: &mut Option<String>,
    logs: Option<&(String, String)>,
    ready: bool,
) -> Option<ResourceEvent> {
    let running = containers.iter().filter(|item| item.is_running()).count();
    toolbar(
        ui,
        &format!("{running} running / {} total", containers.len()),
        search,
        "Filter containers",
    );
    if !containers
        .iter()
        .any(|item| selected.as_ref() == Some(&item.id))
    {
        *selected = containers.first().map(|item| item.id.clone());
    }
    let query = search.trim().to_lowercase();
    let visible: Vec<_> = containers
        .iter()
        .filter(|item| {
            matches_query(
                &query,
                [
                    item.names.as_str(),
                    item.image.as_str(),
                    item.state.as_str(),
                    item.id.as_str(),
                ],
            )
        })
        .collect();

    let selected_is_visible = visible
        .iter()
        .any(|item| selected.as_ref() == Some(&item.id));
    let split = ui.available_width() >= SPLIT_AT && selected_is_visible;
    let draw_table = |ui: &mut Ui, selected: &mut Option<String>| {
        let height = if split {
            (ui.ctx().content_rect().height() - 190.0).max(240.0)
        } else {
            244.0
        };
        if let Some(id) = container_table(
            ui,
            &visible,
            selected.as_deref(),
            containers.is_empty(),
            height,
        ) {
            *selected = Some(id);
        }
    };
    let draw_selection = |ui: &mut Ui, selected: Option<&str>| {
        let container = visible
            .iter()
            .find(|item| Some(item.id.as_str()) == selected)?;
        let text = logs
            .filter(|(id, _)| id == &container.id)
            .map(|(_, text)| text.as_str());
        container_inspector(ui, container, text, ready)
    };
    if split {
        ui.horizontal_top(|ui| {
            let table_width = ui.available_width() - INSPECTOR_WIDTH - ui.spacing().item_spacing.x;
            ui.allocate_ui_with_layout(
                vec2(table_width, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(table_width);
                    draw_table(ui, selected);
                },
            );
            ui.allocate_ui_with_layout(
                vec2(INSPECTOR_WIDTH, 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(INSPECTOR_WIDTH);
                    draw_selection(ui, selected.as_deref())
                },
            )
            .inner
        })
        .inner
    } else {
        draw_table(ui, selected);
        draw_selection(ui, selected.as_deref())
    }
}

fn container_table(
    ui: &mut Ui,
    rows: &[&Container],
    selected: Option<&str>,
    empty_inventory: bool,
    height: f32,
) -> Option<String> {
    card()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if rows.is_empty() {
                empty(
                    ui,
                    empty_inventory,
                    "No containers yet.",
                    "Run a container from a local image.",
                );
                return None;
            }
            let width = ui.available_width();
            let mut clicked = None;
            table(ui, "containers", height)
                .column(
                    Column::initial(width * 0.35)
                        .at_least(122.0)
                        .clip(true)
                        .resizable(true),
                )
                .column(Column::remainder().at_least(105.0).clip(true))
                .column(Column::exact(98.0).clip(true))
                .header(28.0, |mut row| {
                    header(&mut row, ["Container", "Image", "State"])
                })
                .body(|body| {
                    body.rows(ROW_HEIGHT, rows.len(), |mut row| {
                        let item = rows[row.index()];
                        let is_selected = selected == Some(item.id.as_str());
                        row.set_selected(is_selected);
                        row.col(|ui| {
                            if ui
                                .add(
                                    Button::selectable(
                                        is_selected,
                                        RichText::new(&item.names).strong(),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Truncate),
                                )
                                .on_hover_text(&item.names)
                                .clicked()
                            {
                                clicked = Some(item.id.clone());
                            }
                        });
                        row.col(|ui| cell(ui, &item.image));
                        row.col(|ui| status(ui, &item.state, state_color(item)));
                    });
                });
            clicked
        })
        .inner
}

fn container_inspector(
    ui: &mut Ui,
    item: &Container,
    logs: Option<&str>,
    ready: bool,
) -> Option<ResourceEvent> {
    card()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Container details").color(MUTED).strong());
            ui.add(Label::new(RichText::new(&item.names).size(22.0).strong()).truncate())
                .on_hover_text(&item.names);
            ui.horizontal_wrapped(|ui| {
                status(ui, &item.state, state_color(item));
                let short_id: String = item.id.chars().take(12).collect();
                ui.label(RichText::new(short_id).monospace().color(MUTED))
                    .on_hover_text(&item.id);
            });
            ui.separator();
            let operation = ui
                .horizontal_wrapped(|ui| {
                    let mut command = None;
                    let running = item.is_running();
                    if primary_button(ui, ready, if running { "Stop" } else { "Start" }).clicked() {
                        let id = item.id.clone();
                        command = Some(ResourceEvent::Apply(if running {
                            Action::Stop(id)
                        } else {
                            Action::Start(id)
                        }));
                    }
                    if ui.add_enabled(ready, Button::new("Restart")).clicked() {
                        command = Some(ResourceEvent::Apply(Action::Restart(item.id.clone())));
                    }
                    if ui
                        .add_enabled(
                            ready && !running,
                            Button::new(RichText::new("Remove").color(DANGER)),
                        )
                        .clicked()
                    {
                        command = Some(ResourceEvent::ConfirmRemoval {
                            name: item.names.clone(),
                            action: Action::RemoveContainer(item.id.clone()),
                        });
                    }
                    command
                })
                .inner;
            ui.separator();
            let read = ui
                .horizontal(|ui| {
                    ui.label(RichText::new("Logs").strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled(ready, Button::new("Read logs")).clicked()
                    })
                    .inner
                })
                .inner;
            if let Some(text) = logs {
                log_output(ui, &item.id, text);
            } else {
                ui.label(RichText::new("Read logs to see this container's output.").color(MUTED));
            }
            operation.or_else(|| read.then(|| ResourceEvent::ReadLogs(item.id.clone())))
        })
        .inner
}

fn log_output(ui: &mut Ui, id: &str, text: &str) {
    Frame::new()
        .fill(INK)
        .corner_radius(6)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::ScrollArea::both()
                .id_salt(("logs", id))
                .max_height(240.0)
                .show(ui, |ui| {
                    let text = if text.is_empty() {
                        "No log output."
                    } else {
                        text
                    };
                    ui.add(
                        Label::new(RichText::new(text).monospace().color(SIDE_TEXT))
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .selectable(true),
                    );
                });
        });
}

fn state_color(item: &Container) -> egui::Color32 {
    if item.is_running() { GREEN } else { MUTED }
}
