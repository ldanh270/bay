//! Scrollable container inventory with a responsive inspector and log output.

use super::chrome::error_excerpt;
use super::resources::{ROW_HEIGHT, ResourceEvent, empty, header, matches_query, table, toolbar};
use super::theme::{
    DANGER, GREEN, INK, MUTED, SIDE_TEXT, card, cell, copy_button, identifier, primary_button,
    status,
};
use crate::engine::{Action, Container};
use crate::process::elapsed_label;
use eframe::egui::{
    self, Align, Button, CursorIcon, Frame, Label, Layout, RichText, Sense, Ui, vec2,
};
use egui_extras::Column;
use std::time::{SystemTime, UNIX_EPOCH};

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
    logs_read_at: Option<SystemTime>,
    ready: bool,
) -> Option<ResourceEvent> {
    let running = containers.iter().filter(|item| item.is_running()).count();
    let query = search.trim().to_lowercase();
    let summary = if query.is_empty() {
        format!("{running} running · {} total", containers.len())
    } else {
        let count = containers
            .iter()
            .filter(|item| container_matches(item, &query))
            .count();
        format!("{count} of {} containers", containers.len())
    };
    let focus_first = toolbar(ui, &summary, search, "Filter by name, image, state or ID");
    if selected.is_none() {
        *selected = containers.first().map(|item| item.id.clone());
    }
    let query = search.trim().to_lowercase();
    let visible: Vec<_> = containers
        .iter()
        .filter(|item| container_matches(item, &query))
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
            focus_first,
        ) {
            *selected = Some(id);
            true
        } else {
            false
        }
    };
    let draw_selection = |ui: &mut Ui, selected: &mut Option<String>, scroll_to_details| {
        if visible.is_empty() {
            return None;
        }
        let mut container = visible
            .iter()
            .copied()
            .find(|item| Some(item.id.as_str()) == selected.as_deref());
        if container.is_none() {
            let previous_exists = containers
                .iter()
                .any(|item| Some(item.id.as_str()) == selected.as_deref());
            let only_result = if query.is_empty() || visible.len() != 1 {
                None
            } else {
                visible.first().copied()
            };
            let item = empty_inspector(ui, previous_exists, only_result)?;
            *selected = Some(item.id.clone());
            container = Some(item);
        }
        container_inspector(ui, container?, logs, logs_read_at, ready, scroll_to_details)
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
                    draw_selection(ui, selected, false)
                },
            )
            .inner
        })
        .inner
    } else {
        let scroll_to_details = draw_table(ui, selected);
        draw_selection(ui, selected, scroll_to_details)
    }
}

fn container_matches(item: &Container, query: &str) -> bool {
    matches_query(
        query,
        [
            &*item.names,
            &item.image,
            &item.state,
            &item.status,
            &item.id,
        ],
    )
}

fn container_table(
    ui: &mut Ui,
    rows: &[&Container],
    selected: Option<&str>,
    empty_inventory: bool,
    height: f32,
    focus_first: bool,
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
            let table = table(ui, "containers", height);
            let table = if focus_first {
                table.vertical_scroll_offset(0.0)
            } else {
                table
            };
            table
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
                        let index = row.index();
                        let item = rows[index];
                        let is_selected = selected == Some(item.id.as_str());
                        row.set_selected(is_selected);
                        let mut name_clicked = false;
                        row.col(|ui| {
                            ui.spacing_mut().button_padding.x = 3.0;
                            let name = ui
                                .add(
                                    Button::selectable(
                                        is_selected,
                                        RichText::new(&item.names).strong(),
                                    )
                                    .frame_when_inactive(false)
                                    .wrap_mode(egui::TextWrapMode::Truncate),
                                )
                                .on_hover_text(&item.names)
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if focus_first && index == 0 {
                                name.request_focus();
                            }
                            name_clicked = name.clicked();
                        });
                        row.col(|ui| cell(ui, &item.image));
                        row.col(|ui| {
                            status(ui, item.health().unwrap_or(&item.state), state_color(item));
                        });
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

fn empty_inspector<'a>(
    ui: &mut Ui,
    previous_exists: bool,
    only_result: Option<&'a Container>,
) -> Option<&'a Container> {
    card()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new("Container details").color(MUTED).strong());
            ui.label(RichText::new("Select a container to view its details.").color(MUTED));
            ui.label(if previous_exists {
                "The selected container is hidden by this filter."
            } else {
                "The previously selected container is no longer in this list."
            });
            only_result.filter(|item| {
                ui.add(
                    Button::new(format!("View {}", item.names))
                        .wrap_mode(egui::TextWrapMode::Truncate),
                )
                .on_hover_text(&item.names)
                .clicked()
            })
        })
        .inner
}

fn container_inspector(
    ui: &mut Ui,
    item: &Container,
    logs: Option<&(String, Result<String, String>)>,
    logs_read_at: Option<SystemTime>,
    ready: bool,
    scroll_to_details: bool,
) -> Option<ResourceEvent> {
    card()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let read = ui
                .horizontal(|ui| {
                    let title = ui.label(RichText::new("Container details").color(MUTED).strong());
                    if scroll_to_details {
                        title.scroll_to_me(Some(Align::Min));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled(ready, Button::new("Read logs")).clicked()
                    })
                    .inner
                })
                .inner;
            let result = logs.filter(|(id, _)| id == &item.id).map(|(_, result)| result);
            let reveal_id = ui.make_persistent_id(("reveal_logs", &item.id));
            let reveal = ui.data_mut(|data| {
                let requested = data.get_temp::<Option<SystemTime>>(reveal_id);
                if read {
                    data.insert_temp(reveal_id, logs_read_at);
                }
                let new_snapshot = requested.is_some_and(|previous| previous != logs_read_at);
                if new_snapshot || matches!(result, Some(Err(_))) && !read {
                    data.remove::<Option<SystemTime>>(reveal_id);
                }
                new_snapshot
            });
            if let Some(Err(error)) = result {
                ui.colored_label(DANGER, error_excerpt(error));
                copy_button(ui, "Copy error", error);
            }
            ui.add(Label::new(RichText::new(&item.names).size(22.0).strong()).truncate())
                .on_hover_text(&item.names);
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
                                id: item.id.clone(),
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
            if item.is_running() {
                ui.label(RichText::new("Stop this container before removing it.").color(MUTED));
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                status(ui, &item.state, state_color(item));
                if let Some(health) = item.health() {
                    ui.colored_label(state_color(item), health);
                } else if item.is_running() {
                    ui.label(RichText::new("Health unavailable").color(MUTED));
                }
                if let Some(code) = item.exit_code() {
                    ui.colored_label(if code == 0 { MUTED } else { DANGER }, format!("Exit code {code}"));
                }
            });
            if !item.status.is_empty() && item.status != item.state {
                ui.label(&item.status);
            }
            if !item.stop_reason.is_empty() {
                ui.colored_label(DANGER, error_excerpt(&item.stop_reason));
                copy_button(ui, "Copy stop reason", &item.stop_reason);
            }
            if item.ports.is_empty() {
                ui.label(RichText::new("Ports: none reported").color(MUTED));
            } else {
                identifier(ui, "Ports", &item.ports);
            }
            identifier(ui, "Name", &item.names);
            identifier(ui, "ID", &item.id);
            identifier(ui, "Image", &item.image);
            ui.separator();
            let log_heading = ui.label(RichText::new("Logs").strong());
            if reveal && matches!(result, Some(Ok(_))) {
                log_heading.scroll_to_me(Some(Align::Min));
            }
            ui.label(RichText::new("Snapshot of up to 128 KiB per stream. Supported engines include timestamps and cap the snapshot at 1,000 lines.").color(MUTED));
            match result {
                Some(Ok(text)) => log_output(ui, &item.id, text, logs_read_at),
                Some(Err(_)) => {}
                None => {
                    ui.label(
                        RichText::new("Read logs to see this container's output.").color(MUTED),
                    );
                }
            }
            follow_guide(ui, &item.id);
            operation.or_else(|| read.then(|| ResourceEvent::ReadLogs(item.id.clone())))
        })
        .inner
}

#[derive(Clone)]
struct LogControls {
    query: String,
    wrap: bool,
}

fn log_output(ui: &mut Ui, id: &str, text: &str, read_at: Option<SystemTime>) {
    if let Some(time) = read_at {
        ui.label(RichText::new(snapshot_time(time)).color(MUTED));
    }
    let controls_id = ui.make_persistent_id(("log_controls", id));
    let mut controls = ui.data_mut(|data| {
        data.get_temp(controls_id).unwrap_or(LogControls {
            query: String::new(),
            wrap: true,
        })
    });
    ui.horizontal_wrapped(|ui| {
        let filter = ui.add(
            egui::TextEdit::singleline(&mut controls.query)
                .hint_text("Search logs")
                .desired_width(98.0),
        );
        filter.on_hover_text("Find matching lines in this snapshot");
        ui.checkbox(&mut controls.wrap, "Wrap");
        if ui
            .add_enabled(!text.is_empty(), Button::new("Copy snapshot"))
            .clicked()
        {
            ui.ctx().copy_text(text.to_owned());
        }
    });
    let query = controls.query.trim().to_lowercase();
    let filtered = (!query.is_empty()).then(|| matching_lines(text, &query));
    let message = if let Some(filtered) = &filtered {
        if filtered.is_empty() {
            "No matching log lines."
        } else {
            filtered
        }
    } else if text.is_empty() {
        "No log output."
    } else {
        text
    };
    Frame::new()
        .fill(INK)
        .corner_radius(6)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let area = if controls.wrap {
                egui::ScrollArea::vertical()
            } else {
                egui::ScrollArea::both()
            };
            area.id_salt(("logs", id))
                .max_height(LOG_VIEWPORT_HEIGHT)
                .show(ui, |ui| {
                    ui.add(
                        Label::new(RichText::new(message).monospace().color(SIDE_TEXT))
                            .wrap_mode(if controls.wrap {
                                egui::TextWrapMode::Wrap
                            } else {
                                egui::TextWrapMode::Extend
                            })
                            .selectable(true),
                    );
                });
        });
    ui.data_mut(|data| data.insert_temp(controls_id, controls));
}

fn matching_lines(text: &str, query: &str) -> String {
    text.lines()
        .filter(|line| line.to_lowercase().contains(query))
        .collect::<Vec<_>>()
        .join("\n")
}

fn snapshot_time(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!(
        "Snapshot at {:02}:{:02}:{:02} UTC ({})",
        (seconds / 3600) % 24,
        (seconds / 60) % 60,
        seconds % 60,
        elapsed_label(time)
    )
}

fn follow_guide(ui: &mut Ui, id: &str) {
    egui::CollapsingHeader::new("Follow in a terminal").show(ui, |ui| {
        ui.label("Open a terminal for the active engine connection. Run this command and press Ctrl+C to stop following.");
        let shell_id = id.replace('\'', "'\\''");
        let command = format!("rdocker container logs --follow -- '{shell_id}'");
        copy_button(ui, "Copy follow command", &command);
        ui.add(Label::new(RichText::new(command).monospace()).wrap().selectable(true));
    });
}

fn state_color(item: &Container) -> egui::Color32 {
    match item.health() {
        Some("Unhealthy") => DANGER,
        Some("Starting") => MUTED,
        _ if item.is_running() => GREEN,
        _ => MUTED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_search_keeps_complete_matching_lines() {
        let snapshot = "2026-11-27T12:30:00Z ready\n2026-11-27T12:31:30Z ERROR limit reached\n[stderr]\nerror opening database";
        assert_eq!(
            matching_lines(snapshot, "error"),
            "2026-11-27T12:31:30Z ERROR limit reached\nerror opening database"
        );
        assert!(matching_lines(snapshot, "missing").is_empty());
    }
}
