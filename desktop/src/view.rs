//! Native window shell and dispatch of view interactions to the application.

use crate::app::Dashboard;
use crate::engine::{Action, Connection, EngineClient};
use eframe::egui::{self, Frame, RichText, Ui};
use std::sync::Arc;
use std::time::Duration;

mod chrome;
mod compose;
mod connection;
mod containers;
mod dialogs;
mod images;
mod resources;
mod theme;

use chrome::HeaderEvent;
use dialogs::{Dialog, DialogResult};
use resources::ResourceEvent;
use theme::{INK, MUTED, PAPER, card};

const PROFILE_KEY: &str = "connection";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Containers,
    Images,
    Compose,
    Connection,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Containers => "Containers",
            Self::Images => "Images",
            Self::Compose => "Compose",
            Self::Connection => "Connection",
        }
    }
}

/// Owns presentation state and routes user intents to the background dashboard.
pub struct Desktop {
    dashboard: Dashboard,
    connect: fn(Connection) -> Arc<dyn EngineClient>,
    connection: Connection,
    draft: Connection,
    connection_error: Option<String>,
    persist: bool,
    page: Page,
    search: String,
    selected: Option<String>,
    dialog: Option<Dialog>,
    compose: compose::ComposeForm,
}

impl Desktop {
    /// Applies the theme and starts fetching the inventory for the chosen profile.
    ///
    /// An explicit startup profile is scoped to this instance. Persisted
    /// settings take precedence over the installer's initial profile.
    pub fn new(
        context: &eframe::CreationContext<'_>,
        profile: Option<Connection>,
        installed: Option<Connection>,
        connect: fn(Connection) -> Arc<dyn EngineClient>,
    ) -> Self {
        theme::style(&context.egui_ctx);
        let persist = profile.is_none();
        let stored = context
            .storage
            .and_then(|storage| eframe::get_value(storage, PROFILE_KEY));
        let connection = profile.or(stored).or(installed).unwrap_or_default();
        let mut dashboard = Dashboard::new(connect(connection.clone()));
        dashboard.refresh();
        Self {
            dashboard,
            connect,
            draft: connection.clone(),
            connection,
            connection_error: None,
            persist,
            page: Page::Containers,
            search: String::new(),
            selected: None,
            dialog: None,
            compose: compose::ComposeForm::default(),
        }
    }

    fn navigate(&mut self, page: Page) {
        if self.page != page {
            self.search.clear();
        }
        self.page = page;
    }

    fn apply_connection(&mut self) {
        if let Err(message) = self.draft.validate() {
            self.connection_error = Some(message);
            return;
        }
        self.connection_error = None;
        self.connection = self.draft.clone();
        self.selected = None;
        self.dashboard
            .connect((self.connect)(self.connection.clone()));
        self.navigate(Page::Containers);
    }

    fn target_label(&self) -> &str {
        if !cfg!(windows) {
            "Local Unix socket"
        } else if self.connection.distro.is_empty() {
            "Default WSL distro"
        } else {
            &self.connection.distro
        }
    }

    fn page(&mut self, ui: &mut Ui) {
        let busy = self.dashboard.busy().is_some();
        let ready = self.dashboard.online && !busy;
        match chrome::heading(ui, self.page, ready, busy) {
            Some(HeaderEvent::Refresh) => self.dashboard.refresh(),
            Some(HeaderEvent::Primary) if self.page == Page::Images => {
                self.dialog = Some(Dialog::Pull(String::new()));
            }
            Some(HeaderEvent::Primary) => self.dialog = Some(Dialog::run(String::new())),
            None => {}
        }
        ui.add_space(8.0);
        let error = if self.page == Page::Connection {
            self.connection_error
                .as_deref()
                .or(self.dashboard.error.as_deref())
        } else {
            self.dashboard.error.as_deref()
        };
        chrome::feedback(ui, self.dashboard.busy(), self.dashboard.notice, error);
        if self.page == Page::Connection {
            if connection::form(ui, &mut self.draft, busy) {
                self.apply_connection();
            }
            return;
        }
        if self.page == Page::Compose {
            if let Some((project, operation)) =
                self.compose
                    .show(ui, ready, self.dashboard.compose_output.as_ref())
            {
                self.dashboard.compose(project, operation);
            }
            if !self.dashboard.online && !busy {
                self.connect_prompt(ui);
            }
            return;
        }
        let Some(snapshot) = &self.dashboard.snapshot else {
            if !busy {
                self.connect_prompt(ui);
            }
            return;
        };
        if !self.dashboard.online {
            ui.label(RichText::new("Showing the last successful inventory.").color(MUTED));
        }
        let next = if self.page == Page::Containers {
            containers::page(
                ui,
                &snapshot.containers,
                &mut self.search,
                &mut self.selected,
                self.dashboard.logs.as_ref(),
                ready,
            )
        } else {
            images::page(ui, &snapshot.images, &mut self.search, ready)
        };
        if let Some(next) = next {
            match next {
                ResourceEvent::Run(image) => self.dialog = Some(Dialog::run(image)),
                ResourceEvent::Apply(action) => self.dashboard.perform(action),
                ResourceEvent::ReadLogs(id) => self.dashboard.read_logs(id),
                ResourceEvent::ConfirmRemoval { name, action } => {
                    self.dialog = Some(Dialog::Remove { name, action })
                }
            }
        }
    }

    fn connect_prompt(&mut self, ui: &mut Ui) {
        card().show(ui, |ui| {
            ui.label(RichText::new("Connect to an engine").size(20.0).strong());
            ui.label("Check the connection settings and make sure the selected engine is running.");
            if ui.button("Open connection settings").clicked() {
                self.navigate(Page::Connection);
            }
        });
    }

    fn render(&mut self, ui: &mut Ui) {
        self.dashboard.poll();
        if self.page != Page::Connection
            && self.dialog.is_none()
            && self.dashboard.busy().is_none()
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F5))
        {
            self.dashboard.refresh();
        }
        let version = self
            .dashboard
            .snapshot
            .as_ref()
            .filter(|_| self.dashboard.online)
            .map(|snapshot| snapshot.version.as_str());
        let page = egui::Panel::left("navigation")
            .exact_size(182.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(INK).inner_margin(17))
            .show(ui, |ui| {
                chrome::navigation(
                    ui,
                    self.page,
                    self.target_label(),
                    version,
                    self.dashboard.busy().is_some(),
                )
            })
            .inner;
        if let Some(page) = page {
            self.navigate(page);
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(PAPER).inner_margin(24))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(self.page.title())
                    .show(ui, |ui| self.page(ui));
            });
        let ctx = ui.ctx();
        if let Some(dialog) = self.dialog.take() {
            match dialog.show(ctx) {
                DialogResult::Open(dialog) => self.dialog = Some(dialog),
                DialogResult::Submitted(action) => {
                    if matches!(&action, Action::Run { .. }) {
                        self.navigate(Page::Containers);
                        self.search.clear();
                    }
                    self.dashboard.perform(action);
                }
                DialogResult::Closed => {}
            }
        }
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
            eframe::set_value(storage, PROFILE_KEY, &self.connection);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::{ComposeOperation, ComposeProject};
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
        fn compose(&self, _: &ComposeProject, _: ComposeOperation) -> Result<String, String> {
            unreachable!("drawing the screen must not run Compose")
        }
    }

    struct Widget {
        label: String,
        origin: Option<(f64, f64)>,
    }

    fn visible_widgets(page: Page, width: f32, search: &str) -> Vec<Widget> {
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
            connection_error: None,
            persist: false,
            page,
            search: search.into(),
            selected: None,
            dialog: None,
            compose: compose::ComposeForm::default(),
        };
        let context = egui::Context::default();
        theme::style(&context);
        context.enable_accesskit();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 540.0),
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
            .filter_map(|(_, node)| {
                let label = node.label().or_else(|| node.value())?.to_owned();
                Some(Widget {
                    label,
                    origin: node.bounds().map(|bounds| (bounds.x0, bounds.y0)),
                })
            })
            .collect()
    }

    fn visible_labels(page: Page, width: f32, search: &str) -> Vec<String> {
        visible_widgets(page, width, search)
            .into_iter()
            .map(|widget| widget.label)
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
            for width in [800.0, 1150.0] {
                let labels = visible_labels(page, width, "");
                for label in required {
                    assert!(
                        labels.iter().any(|value| value == label),
                        "missing {label} at width {width} in {labels:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn compose_page_exposes_project_inputs_and_lifecycle_actions() {
        for width in [800.0, 1150.0] {
            let labels = visible_labels(Page::Compose, width, "");
            for label in [
                "Compose file",
                "Project name (optional)",
                "Build & start",
                "View logs",
                "Down",
            ] {
                assert!(
                    labels.iter().any(|value| value == label),
                    "missing {label} in {labels:?}"
                );
            }
        }
    }

    #[test]
    fn filtering_out_a_container_hides_its_inspector_actions() {
        let labels = visible_labels(Page::Containers, 1150.0, "not-in-inventory");
        assert!(
            labels
                .iter()
                .any(|label| label == "No resources match this filter.")
        );
        assert!(
            !labels
                .iter()
                .any(|label| ["Restart", "Read logs"].contains(&label.as_str()))
        );
    }

    #[test]
    fn the_inspector_stacks_at_the_minimum_width_and_moves_right_in_a_wide_window() {
        fn layout(width: f32) -> ((f64, f64), (f64, f64)) {
            let widgets = visible_widgets(Page::Containers, width, "");
            let origin = |label: &str| {
                widgets
                    .iter()
                    .find(|widget| widget.label == label)
                    .and_then(|widget| widget.origin)
                    .unwrap_or_else(|| panic!("missing bounds for {label} at width {width}"))
            };
            (origin("State"), origin("Container details"))
        }
        let (table, inspector) = layout(800.0);
        assert!(inspector.1 > table.1 && inspector.0 < table.0);
        let (table, inspector) = layout(1150.0);
        assert!(inspector.0 > table.0);
    }
}
