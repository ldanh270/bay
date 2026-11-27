//! Scrollable local image inventory and image-specific actions.

use super::resources::{ResourceEvent, empty, header, matches_query, table, toolbar};
use super::theme::{DANGER, MUTED, card, cell, identifier};
use crate::engine::{Action, Image};
use eframe::egui::{Button, Label, Popup, PopupCloseBehavior, RichText, Ui};
use egui_extras::Column;

const IMAGE_ROW_HEIGHT: f32 = 44.0;

/// Draws locally available image references and their actions.
pub(super) fn page(
    ui: &mut Ui,
    images: &[Image],
    search: &mut String,
    ready: bool,
) -> Option<ResourceEvent> {
    let query = search.trim().to_lowercase();
    let row_matches = |item: &Image, reference: Option<&str>, query: &str| {
        matches_query(
            query,
            [
                item.repository.as_str(),
                item.tag.as_str(),
                item.digest.as_str(),
                item.id.as_str(),
                reference.unwrap_or("untagged"),
            ],
        )
    };
    let count = images
        .iter()
        .filter(|item| row_matches(item, item.reference().as_deref(), &query))
        .count();
    let summary = if query.is_empty() {
        format!("{} local images", images.len())
    } else {
        format!("{count} of {} local images", images.len())
    };
    let focus_first = toolbar(ui, &summary, search, "Filter by reference, digest or ID");
    let query = search.trim().to_lowercase();
    let rows: Vec<_> = images
        .iter()
        .filter_map(|item| {
            let reference = item.reference();
            row_matches(item, reference.as_deref(), &query).then_some((item, reference))
        })
        .collect();
    card()
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if rows.is_empty() {
                empty(
                    ui,
                    images.is_empty(),
                    "No local images.",
                    "Pull an image to run containers from it.",
                );
                return None;
            }
            let mut action = None;
            let height = (ui.ctx().content_rect().height() - 190.0).max(240.0);
            let table = table(ui, "images", height);
            let table = if focus_first { table.vertical_scroll_offset(0.0) } else { table };
            table
                .column(Column::remainder().at_least(154.0).clip(true))
                .column(Column::exact(70.0).clip(true))
                .column(Column::exact(174.0))
                .header(28.0, |mut row| {
                    header(&mut row, ["Image reference", "Size", "Actions"])
                })
                .body(|body| {
                    body.rows(IMAGE_ROW_HEIGHT, rows.len(), |mut row| {
                        let index = row.index();
                        let (item, reference) = &rows[index];
                        let display_name = reference.as_deref().unwrap_or("Untagged");
                        row.col(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                cell(ui, display_name);
                                if !item.id.is_empty() {
                                    let id = item.id.strip_prefix("sha256:").unwrap_or(&item.id);
                                    let short: String = id.chars().take(12).collect();
                                    ui.add(
                                        Label::new(RichText::new(short).monospace().color(MUTED))
                                            .truncate(),
                                    )
                                    .on_hover_text(&item.id);
                                }
                            });
                        });
                        row.col(|ui| cell(ui, &item.size));
                        row.col(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.spacing_mut().button_padding.x = 6.0;
                            let details = ui.button("Details");
                            if focus_first && index == 0 {
                                details.request_focus();
                            }
                            Popup::from_toggle_button_response(&details)
                                .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
                                .frame(card())
                                .show(|ui| image_details(ui, item, reference.as_deref()));

                            let local_reference = item.local_reference();
                            let run = ui
                                .add_enabled(ready && local_reference.is_some(), Button::new("Run"))
                                .on_hover_text("Run with networking disabled. Use Compose for networking and published ports.")
                                .on_disabled_hover_text("Run requires an available engine and a local image reference or full ID.");
                            if run.clicked() && let Some(reference) = local_reference {
                                action = Some(ResourceEvent::Run(reference));
                            }

                            let remove_reference = removal_action(item, reference.as_deref());
                            let remove = ui
                                .add_enabled(
                                    ready && remove_reference.is_some(),
                                    Button::new(RichText::new("Remove").color(DANGER)),
                                )
                                .on_disabled_hover_text("Remove requires an available engine and an unambiguous reference or full ID.");
                            if remove.clicked() && let Some(remove_action) = remove_reference {
                                action = Some(ResourceEvent::ConfirmRemoval {
                                    name: reference.clone().unwrap_or_else(|| item.id.clone()),
                                    id: item.id.clone(),
                                    action: remove_action,
                                });
                            }
                        });
                    });
                });
            action
        })
        .inner
}

fn image_details(ui: &mut Ui, image: &Image, reference: Option<&str>) {
    ui.set_width(360.0);
    if let Some(reference) = reference {
        identifier(ui, "Reference", reference);
    } else {
        ui.strong("Untagged image");
        if image.full_id().is_none() {
            ui.label("The engine did not report a full ID for this image.");
        }
    }
    if !image.id.is_empty() {
        identifier(ui, "ID", &image.id);
    }
    if !image.digest.is_empty() && image.digest != "<none>" {
        identifier(ui, "Digest", &image.digest);
    }
}

fn removal_action(item: &Image, reference: Option<&str>) -> Option<Action> {
    if let Some(reference) = reference {
        Some(Action::RemoveImage(reference.to_owned()))
    } else if item.repository == "<none>" {
        item.full_id()
            .map(|id| Action::RemoveUntaggedImage(id.to_owned()))
    } else {
        None
    }
}
