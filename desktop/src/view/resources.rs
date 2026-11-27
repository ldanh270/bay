//! Shared inventory table controls and actions emitted by resource pages.

use super::theme::MUTED;
use crate::engine::Action;
use eframe::egui::{Align, Key, Layout, RichText, TextEdit, Ui};
use egui_extras::TableBuilder;

pub(super) const ROW_HEIGHT: f32 = 36.0;

/// An operation requested from an inventory table or the inspector.
pub(super) enum ResourceEvent {
    Run(String),
    Apply(Action),
    ReadLogs(String),
    ConfirmRemoval {
        name: String,
        id: String,
        action: Action,
    },
}

pub(super) fn table<'a>(ui: &'a mut Ui, id: &str, height: f32) -> TableBuilder<'a> {
    TableBuilder::new(ui)
        .id_salt(id)
        .striped(true)
        .auto_shrink([false, true])
        // A table inside a height-fitting column may have no available height yet.
        // Give it a viewport to lay out rows in, then let short inventories shrink.
        .min_scrolled_height(height)
        .max_scroll_height(height)
        .cell_layout(Layout::left_to_right(Align::Center))
}

pub(super) fn header(row: &mut egui_extras::TableRow<'_, '_>, labels: [&str; 3]) {
    for text in labels {
        row.col(|ui| {
            ui.label(RichText::new(text).strong().color(MUTED));
        });
    }
}

pub(super) fn toolbar(ui: &mut Ui, summary: &str, search: &mut String, hint: &str) -> bool {
    ui.horizontal(|ui| {
        ui.label(RichText::new(summary).strong().color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let filter = ui.add(
                TextEdit::singleline(search)
                    .desired_width(220.0)
                    .hint_text(hint),
            );
            if !search.is_empty() && ui.small_button("Clear").clicked() {
                search.clear();
                filter.request_focus();
                ui.ctx().request_repaint();
            }
            if filter.changed() {
                ui.ctx().request_repaint();
            }
            filter.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
        })
        .inner
    })
    .inner
}

pub(super) fn empty(ui: &mut Ui, empty_inventory: bool, title: &str, action: &str) {
    ui.add_space(8.0);
    let (title, action) = if empty_inventory {
        (title, action)
    } else {
        (
            "No resources match this filter.",
            "Try another search or clear the filter.",
        )
    };
    ui.label(RichText::new(title).strong().size(17.0));
    ui.label(RichText::new(action).color(MUTED));
    ui.add_space(8.0);
}

pub(super) fn matches_query<'a>(query: &str, fields: impl IntoIterator<Item = &'a str>) -> bool {
    query.is_empty()
        || fields
            .into_iter()
            .any(|value| value.to_lowercase().contains(query))
}
