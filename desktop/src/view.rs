//! Native window shell and dispatch of view interactions to the application.

use crate::app::Dashboard;
use crate::engine::{Connection, EngineClient};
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
    connection_probe: Option<Connection>,
    persist: bool,
    page: Page,
    search: String,
    selected: Option<String>,
    dialog: Option<Dialog>,
    form_pending: bool,
    form_error: Option<String>,
    operation_page: Option<Page>,
    compose: compose::ComposeForm,
}

impl Desktop {
    /// Applies the theme and starts fetching the inventory for the chosen profile.
    ///
    /// An explicit startup profile is scoped to this instance. Saved custom
    /// connections take precedence over the installer's initial profile.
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
        let connection = profile
            .or_else(|| stored.filter(|saved| *saved != Connection::default()))
            .or(installed)
            .unwrap_or_default();
        let mut dashboard = Dashboard::new(connect(connection.clone()));
        dashboard.refresh();
        Self {
            dashboard,
            connect,
            draft: connection.clone(),
            connection,
            connection_error: None,
            connection_probe: None,
            persist,
            page: Page::Containers,
            search: String::new(),
            selected: None,
            dialog: None,
            form_pending: false,
            form_error: None,
            operation_page: None,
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
        if self.dashboard.busy().is_some() {
            return;
        }
        if let Err(message) = self.draft.validate() {
            self.connection_error = Some(message);
            return;
        }
        self.connection_error = None;
        let candidate = self.draft.clone();
        self.dashboard
            .probe_connection((self.connect)(candidate.clone()));
        self.connection_probe = Some(candidate);
    }

    fn poll_jobs(&mut self) {
        self.dashboard.poll();
        if self.dashboard.busy().is_some() {
            return;
        }
        if let Some(candidate) = self.connection_probe.take() {
            match self.dashboard.connection_result.take() {
                Some(Ok(())) => {
                    if self.connection != candidate {
                        self.compose = compose::ComposeForm::default();
                    }
                    self.connection = candidate;
                    self.selected = None;
                    if self.page == Page::Connection {
                        self.navigate(Page::Containers);
                    }
                }
                Some(Err(error)) => self.connection_error = Some(error),
                None => self.connection_error = self.dashboard.operation_error.take(),
            }
        }
        if self.form_pending {
            self.form_pending = false;
            match self.dashboard.form_result.take() {
                Some(Ok(())) => {
                    if let Some(Dialog::Run { .. }) = self.dialog {
                        self.operation_page = Some(Page::Containers);
                        self.navigate(Page::Containers);
                        self.search.clear();
                    }
                    self.dialog = None;
                }
                Some(Err(error)) => self.form_error = Some(error),
                None => self.form_error = self.dashboard.operation_error.take(),
            }
        }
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
        let list_error = self
            .dashboard
            .snapshot
            .as_ref()
            .and_then(|snapshot| match self.page {
                Page::Containers => snapshot
                    .containers_error
                    .as_ref()
                    .map(|error| format!("Could not load containers: {error}")),
                Page::Images => snapshot
                    .images_error
                    .as_ref()
                    .map(|error| format!("Could not load images: {error}")),
                _ => None,
            });
        let resource_ready = ready && list_error.is_none();
        match chrome::heading(ui, self.page, resource_ready, busy) {
            Some(HeaderEvent::Refresh) => self.dashboard.refresh(),
            Some(HeaderEvent::Primary) if self.page == Page::Images => {
                self.dialog = Some(Dialog::Pull(String::new()));
            }
            Some(HeaderEvent::Primary) => self.dialog = Some(Dialog::run(String::new())),
            None => {}
        }
        ui.add_space(8.0);
        let notice = self
            .dashboard
            .notice
            .filter(|_| self.operation_page == Some(self.page));
        let engine_error = self.dashboard.error.as_deref();
        let operation_error = self
            .dashboard
            .operation_error
            .as_deref()
            .filter(|_| self.operation_page == Some(self.page));
        chrome::feedback(ui, self.dashboard.busy(), notice, operation_error);
        chrome::feedback(ui, None, None, engine_error);
        chrome::feedback(ui, None, None, list_error.as_deref());
        if notice.is_some() && (engine_error.is_some() || list_error.is_some()) {
            ui.label("The operation completed, but this list could not be refreshed. Try Refresh.");
        }
        if self.page == Page::Connection {
            if connection::form(ui, &mut self.draft, busy, &mut self.connection_error) {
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
        if list_error.is_some() {
            let has_cached_rows = match self.page {
                Page::Containers => !snapshot.containers.is_empty(),
                Page::Images => !snapshot.images.is_empty(),
                _ => false,
            };
            if !has_cached_rows {
                return;
            }
            if self.dashboard.online {
                ui.label(RichText::new("Showing the last successful inventory.").color(MUTED));
            }
        }
        let next = if self.page == Page::Containers {
            containers::page(
                ui,
                &snapshot.containers,
                &mut self.search,
                &mut self.selected,
                self.dashboard.logs.as_ref(),
                resource_ready,
            )
        } else {
            images::page(ui, &snapshot.images, &mut self.search, resource_ready)
        };
        if let Some(next) = next {
            match next {
                ResourceEvent::Run(image) => self.dialog = Some(Dialog::run(image)),
                ResourceEvent::Apply(action) => {
                    self.operation_page = Some(self.page);
                    self.dashboard.perform(action);
                }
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
        self.poll_jobs();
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
            match dialog.show(ctx, self.form_pending, self.form_error.as_deref()) {
                DialogResult::Open(dialog) => self.dialog = Some(dialog),
                DialogResult::Submitted(action, draft) => {
                    self.operation_page = Some(self.page);
                    self.form_error = None;
                    self.form_pending = draft.is_some();
                    self.dialog = draft;
                    self.dashboard.perform(action);
                }
                DialogResult::Closed => self.form_error = None,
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
            Err("test engine unavailable".into())
        }
        fn perform(&self, _: &Action) -> Result<(), String> {
            Err("test action failed".into())
        }
        fn logs(&self, _: &str) -> Result<String, String> {
            Err("test log request failed".into())
        }
        fn compose(&self, _: &ComposeProject, _: ComposeOperation) -> Result<String, String> {
            Err("test Compose command failed".into())
        }
    }

    struct Widget {
        label: String,
        origin: Option<(f64, f64)>,
    }

    fn seeded_desktop(page: Page, search: &str) -> Desktop {
        let profile = Connection::default();
        let mut dashboard = Dashboard::new(Arc::new(TestEngine));
        dashboard.online = true;
        dashboard.snapshot = Some(Snapshot {
            version: "0.1.0".into(),
            containers: vec![
                Container {
                    id: "f00d".into(),
                    names: "desktop-probe".into(),
                    image: "alpine".into(),
                    state: "running".into(),
                },
                Container {
                    id: "cafe".into(),
                    names: "web-worker".into(),
                    image: "nginx".into(),
                    state: "exited".into(),
                },
            ],
            images: vec![Image {
                repository: "alpine".into(),
                tag: "latest".into(),
                digest: "<none>".into(),
                size: "8MB".into(),
            }],
            ..Snapshot::default()
        });
        Desktop {
            dashboard,
            connect: |_| Arc::new(TestEngine),
            connection: profile.clone(),
            draft: profile,
            connection_error: None,
            connection_probe: None,
            persist: false,
            page,
            search: search.into(),
            selected: None,
            dialog: None,
            form_pending: false,
            form_error: None,
            operation_page: None,
            compose: compose::ComposeForm::default(),
        }
    }

    fn render_page(page: Page, width: f32, search: &str) -> egui::FullOutput {
        let mut app = seeded_desktop(page, search);
        let context = egui::Context::default();
        theme::style(&context);
        context.enable_accesskit();
        render_frame(&mut app, &context, width, vec![])
    }

    fn render_frame(
        app: &mut Desktop,
        context: &egui::Context,
        width: f32,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 540.0),
            )),
            events,
            ..Default::default()
        };
        let mut output = context.run_ui(input, |ui| app.render(ui));
        output.textures_delta.clear();
        output
    }

    fn visible_widgets(page: Page, width: f32, search: &str) -> Vec<Widget> {
        let output = render_page(page, width, search);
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

    fn painted_text(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|clipped| {
            let egui::Shape::Text(text) = &clipped.shape else {
                return None;
            };
            let center = text.visual_bounding_rect().center();
            (text.galley.job.text == label && clipped.clip_rect.contains(center)).then_some(center)
        })
    }

    fn settle(app: &mut Desktop, ctx: &egui::Context) -> egui::FullOutput {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let output = render_frame(app, ctx, 1150.0, vec![]);
            if app.dashboard.busy().is_none() {
                return output;
            }
            assert!(std::time::Instant::now() < deadline, "desktop job hung");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn click(app: &mut Desktop, ctx: &egui::Context, pos: egui::Pos2) {
        render_frame(app, ctx, 1150.0, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            render_frame(
                app,
                ctx,
                1150.0,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    }

    #[test]
    fn failed_connection_keeps_the_current_profile_and_inventory() {
        let mut app = seeded_desktop(Page::Connection, "");
        let ctx = egui::Context::default();
        app.draft.socket = "/tmp/broken.sock".into();
        app.apply_connection();
        settle(&mut app, &ctx);
        assert_eq!(app.connection.socket, "");
        assert_eq!(app.draft.socket, "/tmp/broken.sock");
        assert!(app.page == Page::Connection);
        assert!(app.dashboard.online && app.dashboard.snapshot.is_some());
        assert_eq!(
            app.connection_error.as_deref(),
            Some("test engine unavailable")
        );
    }

    #[test]
    fn failed_run_and_pull_keep_the_form_open_with_its_draft() {
        for (dialog, button) in [
            (Dialog::Pull("alpine:3".into()), "Pull"),
            (
                Dialog::Run {
                    image: "alpine:3".into(),
                    name: "test-name".into(),
                    command: "echo ready".into(),
                },
                "Run",
            ),
        ] {
            let mut app = seeded_desktop(Page::Images, "");
            let ctx = egui::Context::default();
            theme::style(&ctx);
            app.dialog = Some(dialog);
            render_frame(&mut app, &ctx, 1150.0, vec![]);
            let output = render_frame(&mut app, &ctx, 1150.0, vec![]);
            let pos = output
                .shapes
                .iter()
                .rev()
                .find_map(|clipped| {
                    let egui::Shape::Text(text) = &clipped.shape else {
                        return None;
                    };
                    (text.galley.job.text == button).then(|| text.visual_bounding_rect().center())
                })
                .unwrap();
            click(&mut app, &ctx, pos);
            settle(&mut app, &ctx);
            assert!(app.page == Page::Images);
            match app.dialog.as_ref() {
                Some(Dialog::Pull(image)) => assert_eq!(image, "alpine:3"),
                Some(Dialog::Run {
                    image,
                    name,
                    command,
                }) => {
                    assert_eq!(
                        (image.as_str(), name.as_str(), command.as_str()),
                        ("alpine:3", "test-name", "echo ready")
                    );
                }
                _ => panic!("failed {button} discarded the dialog"),
            }
            let output = render_frame(&mut app, &ctx, 1150.0, vec![]);
            assert!(painted_text(&output, "test action failed").is_some());
        }
    }

    #[test]
    fn failed_log_read_replaces_the_previous_output_for_that_container() {
        let mut app = seeded_desktop(Page::Containers, "");
        let ctx = egui::Context::default();
        theme::style(&ctx);
        app.dashboard.logs = Some(("f00d".into(), Ok("stale log line".into())));
        app.dashboard.read_logs("f00d".into());
        let output = settle(&mut app, &ctx);
        assert!(painted_text(&output, "stale log line").is_none());
        assert!(painted_text(&output, "test log request failed").is_some());
    }

    #[test]
    fn compose_failure_does_not_replace_the_inventory_error_or_leak_to_images() {
        let mut app = seeded_desktop(Page::Images, "");
        let ctx = egui::Context::default();
        let project = ComposeProject::new("/work/compose.yaml", "test").unwrap();
        app.dashboard.compose(project, ComposeOperation::Up);
        let output = settle(&mut app, &ctx);
        assert!(painted_text(&output, "test engine unavailable").is_some());
        assert!(painted_text(&output, "test Compose command failed").is_none());
    }

    #[test]
    fn paused_and_restarting_containers_do_not_offer_start_or_remove() {
        for state in ["paused", "restarting"] {
            let mut app = seeded_desktop(Page::Containers, "");
            app.dashboard.snapshot.as_mut().unwrap().containers[0].state = state.into();
            let ctx = egui::Context::default();
            let output = render_frame(&mut app, &ctx, 1150.0, vec![]);
            assert!(painted_text(&output, "Start").is_none(), "{state}");
            assert!(painted_text(&output, "Remove").is_none(), "{state}");
        }
    }

    #[test]
    fn compact_window_keeps_the_first_containers_log_action_in_view() {
        let mut app = seeded_desktop(Page::Containers, "");
        let ctx = egui::Context::default();
        theme::style(&ctx);
        let containers = &mut app.dashboard.snapshot.as_mut().unwrap().containers;
        for idx in 0..2 {
            containers.push(Container {
                id: format!("other-{idx}"),
                names: format!("worker-{idx}"),
                image: "alpine".into(),
                state: "running".into(),
            });
        }
        let output = render_frame(&mut app, &ctx, 800.0, vec![]);
        assert!(painted_text(&output, "Read logs").is_some());
    }

    #[test]
    fn container_table_paints_its_rows_inside_the_viewport() {
        for width in [1150.0, 800.0] {
            let output = render_page(Page::Containers, width, "");
            let position = |label| {
                painted_text(&output, label)
                    .unwrap_or_else(|| panic!("{label} is clipped or missing at width {width}"))
            };
            let first = position("alpine");
            let second = position("nginx");
            assert!(first.y < second.y, "the first table row is missing");
            assert!((position("web-worker").y - second.y).abs() < 6.0);
            assert!((position("exited").y - second.y).abs() < 6.0);
        }
    }

    #[test]
    fn clicking_a_container_image_cell_selects_its_row() {
        let mut app = seeded_desktop(Page::Containers, "");
        let context = egui::Context::default();
        theme::style(&context);
        let width = 1150.0;
        let output = render_frame(&mut app, &context, width, vec![]);
        let pos = painted_text(&output, "nginx").expect("second row's image cell");
        assert_eq!(app.selected.as_deref(), Some("f00d"));

        click(&mut app, &context, pos);
        assert_eq!(app.selected.as_deref(), Some("cafe"));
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
        for (search, message) in [
            ("not-in-inventory", "No resources match this filter."),
            (" NGINX ", "Select a container to view its details."),
        ] {
            let labels = visible_labels(Page::Containers, 1150.0, search);
            assert!(labels.iter().any(|label| label == message));
            assert!(
                !labels
                    .iter()
                    .any(|label| ["Restart", "Read logs"].contains(&label.as_str()))
            );
        }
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
