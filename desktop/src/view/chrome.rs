//! Navigation, page actions and operation feedback shared by the desktop pages.

use super::Page;
use super::theme::{DANGER, GREEN, INK, MINT, SIDE_MUTED, SIDE_TEXT, primary_button, status};
use eframe::egui::{self, Align, Button, Color32, Frame, Layout, RichText, Stroke, Ui, vec2};

const NAV_HOVER: Color32 = Color32::from_rgb(44, 65, 54);

pub(super) enum HeaderEvent {
    Refresh,
    Primary,
}

pub(super) fn navigation(
    ui: &mut Ui,
    current: Page,
    target: &str,
    version: Option<&str>,
    connecting: bool,
) -> Option<Page> {
    ui.horizontal(|ui| {
        Frame::new()
            .fill(MINT)
            .corner_radius(7)
            .inner_margin(8)
            .show(ui, |ui| {
                ui.label(
                    RichText::new("r_")
                        .monospace()
                        .strong()
                        .size(16.0)
                        .color(INK),
                );
            });
        ui.label(
            RichText::new("rdocker")
                .strong()
                .size(22.0)
                .color(SIDE_TEXT),
        );
    });
    ui.add_space(28.0);
    let clicked = ui
        .scope(|ui| {
            ui.visuals_mut().widgets.hovered.bg_fill = NAV_HOVER;
            ui.visuals_mut().widgets.active.bg_fill = NAV_HOVER;
            let mut clicked = None;
            for page in [
                Page::Containers,
                Page::Images,
                Page::Compose,
                Page::Connection,
            ] {
                let active = current == page;
                if page == Page::Connection {
                    ui.add_space(14.0);
                }
                let text = RichText::new(page.title()).size(15.0).color(if active {
                    INK
                } else {
                    SIDE_TEXT
                });
                let button = Button::new(text)
                    .fill(if active { MINT } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .min_size(vec2(ui.available_width(), 38.0));
                if ui.add(button).clicked() {
                    clicked = Some(page);
                }
            }
            clicked
        })
        .inner;
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        ui.add(egui::Label::new(RichText::new(target).size(12.0).color(SIDE_MUTED)).truncate())
            .on_hover_text(target);
        if let Some(version) = version {
            status(ui, &format!("Engine {version}"), MINT);
        } else {
            status(
                ui,
                if connecting {
                    "Connecting"
                } else {
                    "Engine offline"
                },
                SIDE_TEXT,
            );
        }
    });
    clicked
}

pub(super) fn heading(ui: &mut Ui, page: Page, ready: bool, busy: bool) -> Option<HeaderEvent> {
    ui.horizontal(|ui| {
        ui.label(RichText::new(page.title()).size(32.0).strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let primary = match page {
                Page::Containers => Some("Run container"),
                Page::Images => Some("Pull image"),
                Page::Compose => None,
                Page::Connection => return None,
            };
            let new = primary.is_some_and(|label| primary_button(ui, ready, label).clicked());
            let refresh = ui
                .add_enabled(!busy, Button::new("Refresh"))
                .on_hover_text("Refresh resources (F5)")
                .clicked();
            if new {
                Some(HeaderEvent::Primary)
            } else if refresh {
                Some(HeaderEvent::Refresh)
            } else {
                None
            }
        })
        .inner
    })
    .inner
}

pub(super) fn feedback(ui: &mut Ui, busy: Option<&str>, notice: Option<&str>, error: Option<&str>) {
    if let Some(operation) = busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(operation);
        });
    }
    if let Some(notice) = notice {
        ui.colored_label(GREEN, notice);
    }
    if let Some(error) = error {
        Frame::new()
            .fill(Color32::from_rgb(250, 232, 225))
            .corner_radius(7)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.colored_label(DANGER, error);
            });
    }
}
