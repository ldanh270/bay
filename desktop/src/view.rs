//! Desktop shell, navigation and dispatch of interactions to the application.

use crate::app::Dashboard;
use crate::engine::{Connection, EngineClient};
use eframe::egui::{self, Button, Color32, Frame, RichText, Stroke, Ui, vec2};
use std::sync::Arc;
use std::time::Duration;

mod dialogs;
mod resources;
mod theme;

use dialogs::Dialog;
use theme::{
    DANGER, GREEN, INK, MINT, PAPER, SIDE_TEXT, card, field, primary_button, status, style,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Containers,
    Images,
    Connection,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Containers => "Containers",
            Self::Images => "Images",
            Self::Connection => "Connection",
        }
    }
}

/// Native window state for resource pages and connection settings.
pub struct Desktop {
    dashboard: Dashboard,
    connect: fn(Connection) -> Arc<dyn EngineClient>,
    connection: Connection,
    draft: Connection,
    persist: bool,
    page: Page,
    search: String,
    selected: Option<String>,
    dialog: Option<Dialog>,
}

impl Desktop {
    /// Applies the theme and starts an asynchronous read of the chosen profile.
    pub fn new(
        context: &eframe::CreationContext<'_>,
        profile: Option<Connection>,
        connect: fn(Connection) -> Arc<dyn EngineClient>,
    ) -> Self {
        style(&context.egui_ctx);
        let persist = profile.is_none();
        let stored = context
            .storage
            .and_then(|storage| eframe::get_value(storage, "connection"));
        let connection = profile.or(stored).unwrap_or_default();
        let mut dashboard = Dashboard::new(connect(connection.clone()));
        dashboard.refresh();
        Self {
            dashboard,
            connect,
            draft: connection.clone(),
            connection,
            persist,
            page: Page::Containers,
            search: String::new(),
            selected: None,
            dialog: None,
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            Frame::new()
                .fill(MINT)
                .corner_radius(6)
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("r_")
                            .monospace()
                            .strong()
                            .size(17.0)
                            .color(INK),
                    );
                });
            ui.label(
                RichText::new("rdocker")
                    .size(23.0)
                    .strong()
                    .color(SIDE_TEXT),
            );
        });
        ui.add_space(34.0);
        for page in [Page::Containers, Page::Images, Page::Connection] {
            let selected = self.page == page;
            let color = if selected { INK } else { SIDE_TEXT };
            let fill = if selected { MINT } else { INK };
            let nav = Button::new(RichText::new(page.title()).size(15.0).color(color))
                .fill(fill)
                .stroke(Stroke::NONE)
                .min_size(vec2(ui.available_width(), 36.0));
            if ui.add(nav).clicked() {
                if self.page != page {
                    self.search.clear();
                }
                self.page = page;
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let target = self.connection.distro.trim();
            let target = if cfg!(windows) && target.is_empty() {
                "Default WSL distro"
            } else if cfg!(windows) {
                target
            } else {
                "Local Unix socket"
            };
            ui.label(RichText::new(target).size(12.0).color(SIDE_TEXT));
            if let Some(snapshot) = self
                .dashboard
                .snapshot
                .as_ref()
                .filter(|_| self.dashboard.online)
            {
                status(ui, &format!("Engine {}", snapshot.version), MINT);
            } else if self.dashboard.busy().is_some() {
                status(ui, "Connecting", SIDE_TEXT);
            } else {
                status(ui, "Engine offline", SIDE_TEXT);
            }
        });
    }

    fn page(&mut self, ui: &mut Ui) {
        let busy = self.dashboard.busy().is_some();
        let ready = self.dashboard.online && !busy;
        egui::ScrollArea::vertical().id_salt("page").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(self.page.title()).size(36.0).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.page != Page::Connection
                        && ui.add_enabled(!busy, Button::new("Refresh")).clicked()
                    {
                        self.dashboard.refresh();
                    }
                    match self.page {
                        Page::Containers
                            if primary_button(ui, ready, "Run container").clicked() =>
                        {
                            self.open_run(String::new());
                        }
                        Page::Images if primary_button(ui, ready, "Pull image").clicked() => {
                            self.dialog = Some(Dialog::Pull(String::new()));
                        }
                        _ => {}
                    }
                });
            });
            ui.add_space(10.0);
            if let Some(operation) = self.dashboard.busy() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(operation);
                });
            }
            if let Some(notice) = self.dashboard.notice {
                ui.colored_label(GREEN, notice);
            }
            if let Some(error) = self.dashboard.error.as_deref() {
                Frame::new()
                    .fill(Color32::from_rgb(249, 229, 221))
                    .corner_radius(7)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.colored_label(DANGER, error);
                    });
            }
            ui.add_space(15.0);
            match self.page {
                Page::Connection => self.connection_page(ui, busy),
                Page::Containers | Page::Images if self.dashboard.snapshot.is_none() => {
                    if !busy {
                        card().show(ui, |ui| {
                            ui.label(RichText::new("Connect to rdockerd").size(19.0).strong());
                            ui.label(
                                "Choose the engine connection and make sure rdockerd is running.",
                            );
                            if ui.button("Open connection settings").clicked() {
                                self.page = Page::Connection;
                            }
                        });
                    }
                }
                Page::Containers => self.container_page(ui, ready),
                Page::Images => self.image_page(ui, ready),
            }
        });
    }

    fn connection_page(&mut self, ui: &mut Ui, busy: bool) {
        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label("Settings apply to a running rdockerd engine.");
            ui.add_space(9.0);
            if cfg!(windows) {
                field(
                    ui,
                    "WSL distribution",
                    &mut self.draft.distro,
                    "Default distribution when blank",
                );
                field(
                    ui,
                    "WSL user",
                    &mut self.draft.user,
                    "Default user when blank",
                );
            }
            field(
                ui,
                "rdocker executable",
                &mut self.draft.client,
                "rdocker or an absolute Linux path",
            );
            field(
                ui,
                "Docker CLI executable (optional)",
                &mut self.draft.docker_cli,
                "docker on PATH when blank",
            );
            field(
                ui,
                "Unix socket (optional)",
                &mut self.draft.socket,
                "/run/user/1000/rdocker.sock",
            );
            ui.add_space(10.0);
            if primary_button(ui, !busy, "Apply and connect").clicked() {
                match self.draft.validate() {
                    Ok(()) => {
                        self.connection = self.draft.clone();
                        self.selected = None;
                        self.dashboard
                            .connect((self.connect)(self.connection.clone()));
                        self.page = Page::Containers;
                    }
                    Err(message) => self.dashboard.error = Some(message),
                }
            }
        });
    }
}

impl Desktop {
    fn render(&mut self, ui: &mut Ui) {
        self.dashboard.poll();
        egui::Panel::left("navigation")
            .exact_size(190.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(INK).inner_margin(18))
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default()
            .frame(Frame::new().fill(PAPER).inner_margin(26))
            .show(ui, |ui| self.page(ui));
        let ctx = ui.ctx();
        self.show_dialog(ctx);
        if self.dashboard.busy().is_some() {
            ctx.request_repaint_after(Duration::from_millis(75));
        }
    }
}

impl eframe::App for Desktop {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.render(ui);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if self.persist {
            eframe::set_value(storage, "connection", &self.connection);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Action, Container, Image, Snapshot};

    struct TestEngine;

    impl EngineClient for TestEngine {
        fn snapshot(&self) -> Result<Snapshot, String> {
            unreachable!("the headless screen uses a seeded inventory")
        }
        fn perform(&self, _: &Action) -> Result<(), String> {
            unreachable!("drawing the screen must not execute an action")
        }
        fn logs(&self, _: &str) -> Result<String, String> {
            unreachable!("drawing the screen must not read a process")
        }
    }

    fn visible_labels(page: Page) -> Vec<String> {
        let profile = Connection::default();
        let mut dashboard = Dashboard::new(Arc::new(TestEngine));
        dashboard.online = true;
        dashboard.snapshot = Some(Snapshot {
            version: "0.1.0".into(),
            containers: vec![Container {
                id: "f00d".into(),
                names: "desktop-probe".into(),
                image: "alpine".into(),
                state: "running".into(),
            }],
            images: vec![Image {
                repository: "alpine".into(),
                tag: "latest".into(),
                digest: "<none>".into(),
                size: "8MB".into(),
            }],
        });
        let mut app = Desktop {
            dashboard,
            connect: |_| Arc::new(TestEngine),
            connection: profile.clone(),
            draft: profile,
            persist: false,
            page,
            search: String::new(),
            selected: None,
            dialog: None,
        };
        let context = egui::Context::default();
        style(&context);
        context.enable_accesskit();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(880.0, 560.0),
            )),
            ..Default::default()
        };
        let mut output = context.run_ui(input, |ui| app.render(ui));
        output.textures_delta.clear();
        assert!(!output.shapes.is_empty());
        output
            .platform_output
            .accesskit_update
            .expect("accessibility tree")
            .nodes
            .into_iter()
            .filter_map(|(_, node)| node.label().or_else(|| node.value()).map(str::to_owned))
            .collect()
    }

    #[test]
    fn desktop_pages_render_live_resources_and_actions_without_a_window() {
        for (page, required) in [
            (Page::Containers, ["desktop-probe", "Read logs", "Restart"]),
            (Page::Images, ["alpine:latest", "Pull image", "Run"]),
            (
                Page::Connection,
                [
                    "rdocker executable",
                    "Apply and connect",
                    "Unix socket (optional)",
                ],
            ),
        ] {
            let labels = visible_labels(page);
            for label in required {
                assert!(
                    labels.iter().any(|value| value == label),
                    "missing {label} in {labels:?}"
                );
            }
        }
    }
}
