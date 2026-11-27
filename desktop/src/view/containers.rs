//! Scrollable container inventory with a responsive inspector and log output.

use super::resources::{ROW_HEIGHT, ResourceEvent, empty, header, matches_query, table, toolbar};
use super::theme::{DANGER, GREEN, INK, MUTED, SIDE_TEXT, card, cell, primary_button, status};
use crate::engine::{Action, Container};
use eframe::egui::{
    self, Align, Button, CursorIcon, Frame, Label, Layout, RichText, Sense, Ui, vec2,
};
use egui_extras::Column;

const INSPECTOR_WIDTH: f32 = 300.0;
const SPLIT_AT: f32 = 850.0;
const MIN_NAME_WIDTH: f32 = 122.0;
const LOG_VIEWPORT_HEIGHT: f32 = 240.0;

/// Draws the current container list and the inspector for the selected ID.
pub(super) fn page(
    ui: &mut Ui,
    containers: &[Container],
    search: &mut String,
    selected: &mut Option<String>,
    logs: Option<&(String, Result<String, String>)>,
    ready: bool,
) -> Option<ResourceEvent> {
    let running = containers.iter().filter(|item| item.is_running()).count();
    toolbar(
        ui,
        &format!("{running} running · {} total", containers.len()),
        search,
        "Filter by name, image, state or ID",
    );
    if selected.is_none() {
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

    let split = ui.available_width() >= SPLIT_AT && !visible.is_empty();
    let height = if split {
        (ui.ctx().content_rect().height() - 190.0).max(240.0)
    } else {
        // Reserve room for the inspector controls below the table.
        (ui.ctx().content_rect().height() - 360.0).clamp(108.0, 244.0)
    };
    let draw_table = |ui: &mut Ui, selected: &mut Option<String>| {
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
        if visible.is_empty() {
            return None;
        }
        let container = visible
            .iter()
            .copied()
            .find(|item| Some(item.id.as_str()) == selected);
        container_inspector(ui, container, logs, ready)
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
            ui.style_mut().interaction.selectable_labels = false;
            table(ui, "containers", height)
                .sense(Sense::click() - Sense::FOCUSABLE)
                .column(
                    Column::initial(width * 0.35)
                        .range(MIN_NAME_WIDTH..=(width * 0.5).max(MIN_NAME_WIDTH))
                        .clip(true)
                        .resizable(true),
                )
                .column(Column::remainder().at_least(105.0).clip(true))
                .column(Column::exact(108.0).clip(true))
                .header(28.0, |mut row| {
                    header(&mut row, ["Container", "Image", "State"])
                })
                .body(|body| {
                    body.rows(ROW_HEIGHT, rows.len(), |mut row| {
                        let item = rows[row.index()];
                        let is_selected = selected == Some(item.id.as_str());
                        row.set_selected(is_selected);
                        let mut name_clicked = false;
                        row.col(|ui| {
                            ui.spacing_mut().button_padding.x = 3.0;
                            name_clicked = ui
                                .add(
                                    Button::selectable(
                                        is_selected,
                                        RichText::new(&item.names).strong(),
                                    )
                                    .frame_when_inactive(false)
                                    .wrap_mode(egui::TextWrapMode::Truncate),
                                )
                                .on_hover_text(&item.names)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked();
                        });
                        row.col(|ui| cell(ui, &item.image));
                        row.col(|ui| status(ui, &item.state, state_color(item)));
                        let row_response = row.response().on_hover_cursor(CursorIcon::PointingHand);
                        if name_clicked || row_response.clicked() {
                            clicked = Some(item.id.clone());
                        }
                    });
                });
            clicked
        })
        .inner
}

fn container_inspector(
    ui: &mut Ui,
    item: Option<&Container>,
    logs: Option<&(String, Result<String, String>)>,
    ready: bool,
) -> Option<ResourceEvent> {
    card()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let Some(item) = item else {
                ui.label(RichText::new("Container details").color(MUTED).strong());
                ui.label(RichText::new("Select a container to view its details.").color(MUTED));
                return None;
            };
            let read = ui
                .horizontal(|ui| {
                    ui.label(RichText::new("Container details").color(MUTED).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled(ready, Button::new("Read logs")).clicked()
                    })
                    .inner
                })
                .inner;
            ui.add(Label::new(RichText::new(&item.names).size(22.0).strong()).truncate())
                .on_hover_text(&item.names);
            ui.horizontal_wrapped(|ui| {
                status(ui, &item.state, state_color(item));
                let short_id: String = item.id.chars().take(12).collect();
                ui.label(RichText::new(short_id).monospace().color(MUTED))
                    .on_hover_text(&item.id);
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Image").color(MUTED));
                cell(ui, &item.image);
            });
            ui.separator();
            let operation = ui
                .horizontal_wrapped(|ui| {
                    let mut command = None;
                    let running = item.is_running();
                    let stopped = matches!(item.state.as_str(), "created" | "exited");
                    let can_remove = stopped || item.state == "dead";
                    if (running || stopped)
                        && primary_button(ui, ready, if running { "Stop" } else { "Start" })
                            .clicked()
                    {
                        let id = item.id.clone();
                        command = Some(ResourceEvent::Apply(if running {
                            Action::Stop(id)
                        } else {
                            Action::Start(id)
                        }));
                    }
                    if (running || stopped)
                        && ui.add_enabled(ready, Button::new("Restart")).clicked()
                    {
                        command = Some(ResourceEvent::Apply(Action::Restart(item.id.clone())));
                    }
                    if can_remove || running {
                        let remove = ui.add_enabled(
                            ready && can_remove,
                            Button::new(RichText::new("Remove").color(DANGER)),
                        );
                        if running {
                            remove
                                .on_disabled_hover_text("Stop this container before removing it.");
                        } else if remove.clicked() {
                            command = Some(ResourceEvent::ConfirmRemoval {
                                name: item.names.clone(),
                                action: Action::RemoveContainer(item.id.clone()),
                            });
                        }
                    }
                    if !running && !stopped && !can_remove {
                        ui.label(
                            RichText::new("Lifecycle controls are unavailable in this state.")
                                .color(MUTED),
                        );
                    }
                    command
                })
                .inner;
            ui.separator();
            ui.label(RichText::new("Logs").strong());
            match logs
                .filter(|(id, _)| id == &item.id)
                .map(|(_, result)| result)
            {
                Some(Ok(text)) => log_output(ui, &item.id, text),
                Some(Err(error)) => {
                    ui.colored_label(DANGER, error);
                }
                None => {
                    ui.label(
                        RichText::new("Read logs to see this container's output.").color(MUTED),
                    );
                }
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
                .min_scrolled_height(LOG_VIEWPORT_HEIGHT)
                .max_height(LOG_VIEWPORT_HEIGHT)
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
