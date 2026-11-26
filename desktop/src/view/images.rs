//! Scrollable local image inventory and image-specific actions.

use super::resources::{ROW_HEIGHT, ResourceEvent, empty, header, matches_query, table, toolbar};
use super::theme::{card, cell};
use crate::engine::{Action, Image};
use eframe::egui::{Button, Ui};
use egui_extras::Column;

/// Draws locally available image references and their actions.
pub(super) fn page(
    ui: &mut Ui,
    images: &[Image],
    search: &mut String,
    ready: bool,
) -> Option<ResourceEvent> {
    toolbar(
        ui,
        &format!("{} image references", images.len()),
        search,
        "Filter images",
    );
    let query = search.trim().to_lowercase();
    let rows: Vec<_> = images
        .iter()
        .filter_map(|item| {
            let reference = item.reference();
            matches_query(
                &query,
                [
                    item.repository.as_str(),
                    item.tag.as_str(),
                    item.digest.as_str(),
                    reference.as_deref().unwrap_or(""),
                ],
            )
            .then_some((item, reference))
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
            table(ui, "images", height)
                .column(Column::remainder().at_least(156.0).clip(true))
                .column(Column::exact(76.0).clip(true))
                .column(Column::exact(166.0))
                .header(28.0, |mut row| {
                    header(&mut row, ["Repository and tag", "Size", "Actions"])
                })
                .body(|body| {
                    body.rows(ROW_HEIGHT, rows.len(), |mut row| {
                        let (item, reference) = &rows[row.index()];
                        row.col(|ui| cell(ui, reference.as_deref().unwrap_or(&item.repository)));
                        row.col(|ui| cell(ui, &item.size));
                        row.col(|ui| {
                            if let Some(reference) = reference {
                                ui.horizontal(|ui| {
                                    if ui.add_enabled(ready, Button::new("Run")).clicked() {
                                        action = Some(ResourceEvent::Run(reference.clone()));
                                    }
                                    if ui.add_enabled(ready, Button::new("Remove")).clicked() {
                                        action = Some(ResourceEvent::ConfirmRemoval {
                                            name: reference.clone(),
                                            action: Action::RemoveImage(reference.clone()),
                                        });
                                    }
                                });
                            }
                        });
                    });
                });
            action
        })
        .inner
}
