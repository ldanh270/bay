//! Native window shell and dispatch of view interactions to the application.

use crate::app::Dashboard;
use crate::compose::{ComposeOperation, ComposeProject};
use crate::engine::{Connection, EngineClient};
use crate::process::elapsed_label;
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
use dialogs::{Dialog, DialogEnvironment, DialogResult};
use resources::ResourceEvent;
use theme::{INK, MUTED, PAPER, card};

const PROFILE_KEY: &str = "connection";
const RECENT_COMPOSE_KEY: &str = "compose-profile";

#[derive(serde::Deserialize, serde::Serialize)]
struct RecentCompose {
    profile: Connection,
    project: ComposeProject,
}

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
    installed: Option<Connection>,
    connection_error: Option<String>,
    connection_probe: Option<Connection>,
    persist: bool,
    page: Page,
    container_search: String,
    image_search: String,
    selected: Option<String>,
    dialog: Option<Dialog>,
    form_pending: bool,
    form_in_background: bool,
    form_error: Option<String>,
    return_to_run: Option<Dialog>,
    operation_page: Option<Page>,
    compose: compose::ComposeForm,
    recent_compose: Vec<RecentCompose>,
    confirm_exit: bool,
    allow_exit: bool,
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
            .or_else(|| installed.clone())
            .unwrap_or_default();
        let recent_compose: Vec<RecentCompose> = if persist {
            context
                .storage
                .and_then(|storage| eframe::get_value(storage, RECENT_COMPOSE_KEY))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut compose = compose::ComposeForm::default();
        compose.restore(
            recent_compose
                .iter()
                .find(|recent| recent.profile == connection)
                .map(|recent| &recent.project),
        );
        let mut dashboard = Dashboard::new(connect(connection.clone()));
        dashboard.refresh();
        Self {
            dashboard,
            connect,
            draft: connection.clone(),
            installed,
            connection,
            connection_error: None,
            connection_probe: None,
            persist,
            page: Page::Containers,
            container_search: String::new(),
            image_search: String::new(),
            selected: None,
            dialog: None,
            form_pending: false,
            form_in_background: false,
            form_error: None,
            return_to_run: None,
            operation_page: None,
            compose,
            recent_compose,
            confirm_exit: false,
            allow_exit: false,
        }
    }

    fn navigate(&mut self, page: Page) {
        if self.page == Page::Compose && page != self.page {
            self.compose.cancel_removal();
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
        self.dashboard.probe_connection(
            (self.connect)(candidate.clone()),
            connection::description(&candidate),
        );
        self.connection_probe = Some(candidate);
    }

    fn poll_jobs(&mut self) {
        self.dashboard.poll();
        if self.dashboard.primary_busy() {
            return;
        }
        if let Some(candidate) = self.connection_probe.take() {
            match self.dashboard.connection_result.take() {
                Some(Ok(())) => {
                    if self.connection != candidate {
                        self.compose.restore(
                            self.recent_compose
                                .iter()
                                .find(|recent| recent.profile == candidate)
                                .map(|recent| &recent.project),
                        );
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
                    if matches!(self.dialog, Some(Dialog::Run { .. })) && !self.form_in_background {
                        self.operation_page = Some(Page::Containers);
                        self.navigate(Page::Containers);
                        self.container_search.clear();
                    }
                    self.dialog = self.return_to_run.take();
                    self.form_in_background = false;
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

    fn start_compose(&mut self, project: ComposeProject, operation: ComposeOperation) {
        self.recent_compose
            .retain(|recent| recent.profile != self.connection);
        self.recent_compose.insert(
            0,
            RecentCompose {
                profile: self.connection.clone(),
                project: project.clone().unconfirmed(),
            },
        );
        self.recent_compose.truncate(12);
        self.dashboard.compose(project, operation);
    }

    fn can_refresh_page(&self) -> bool {
        match self.page {
            Page::Connection => false,
            Page::Compose => {
                self.dashboard.online
                    && self.dashboard.busy().is_none()
                    && self.compose.project().is_some()
                    && !self.compose.removal_pending()
            }
            _ => self.dashboard.can_refresh(),
        }
    }

    fn refresh_page(&mut self) {
        if !self.can_refresh_page() {
            return;
        }
        if self.page == Page::Compose {
            if let Some(project) = self.compose.project() {
                self.start_compose(project, ComposeOperation::Status);
            }
        } else {
            self.dashboard.refresh();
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
        match chrome::heading(
            ui,
            self.page,
            resource_ready && self.dialog.is_none(),
            self.can_refresh_page(),
        ) {
            Some(HeaderEvent::Refresh) => self.refresh_page(),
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
        let details = self.dashboard.job_details();
        let job_label = self.dashboard.busy().map(|operation| {
            if let Some((subject, elapsed, _)) = &details {
                format!("{operation} · {subject} · {}s", elapsed.as_secs())
            } else {
                operation.into()
            }
        });
        chrome::feedback(ui, job_label.as_deref(), notice, operation_error);
        if let Some((_, _, Some(line))) = &details {
            ui.add(egui::Label::new(RichText::new(line).color(MUTED)).truncate())
                .on_hover_text(line);
        }
        if (self.dialog.is_none() || self.form_in_background)
            && self.dashboard.can_cancel_command()
            && chrome::stop_command_button(ui)
        {
            self.dashboard.cancel_command();
        }
        if let Some(error) = engine_error {
            card().show(ui, |ui| connection::diagnosis(ui, error));
        }
        chrome::feedback(ui, None, None, list_error.as_deref());
        if notice.is_some() && (engine_error.is_some() || list_error.is_some()) {
            ui.label("The operation completed, but this list could not be refreshed. Try Refresh.");
        }
        if self.form_in_background && self.dialog.is_some() {
            let label = if self.form_pending {
                "View running operation"
            } else {
                "Review failed operation"
            };
            if let Some(error) = &self.form_error {
                chrome::feedback(ui, None, None, Some(error));
            }
            if ui.button(label).clicked() {
                self.form_in_background = false;
            }
        }
        if self.page == Page::Connection {
            connection::active_profile(ui, &self.connection, self.installed.as_ref());
            if let Some(snapshot) = &self.dashboard.snapshot
                && self.dashboard.online
                && !snapshot.engine_name.is_empty()
            {
                ui.small(format!(
                    "Engine: {} {}",
                    snapshot.engine_name, snapshot.version
                ));
            }
            if connection::form(
                ui,
                &self.connection,
                self.installed.as_ref(),
                &mut self.draft,
                busy,
                &mut self.connection_error,
            ) {
                self.apply_connection();
            }
            return;
        }
        if self.page == Page::Compose {
            let project = self.compose.project();
            let outputs = project.as_ref().and_then(|project| {
                self.dashboard
                    .compose_outputs(project)
                    .map(|outputs| (project, outputs))
            });
            let target = connection::description(&self.connection);
            let rdockerd_active = self
                .dashboard
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.engine_name.eq_ignore_ascii_case("rdocker"));
            if let Some((project, operation)) =
                self.compose
                    .show(ui, ready, rdockerd_active, &target, outputs)
            {
                self.start_compose(project, operation);
            }
            if !self.dashboard.online && !busy {
                self.connect_prompt(ui);
            }
            return;
        }
        if !self.dashboard.online && !busy {
            self.connect_prompt(ui);
        }
        let Some(snapshot) = &self.dashboard.snapshot else {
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
        let updated_at = match self.page {
            Page::Containers => self.dashboard.containers_updated_at,
            Page::Images => self.dashboard.images_updated_at,
            _ => None,
        };
        if let Some(time) = updated_at {
            ui.label(
                RichText::new(format!("Last refreshed {}", elapsed_label(time)))
                    .small()
                    .color(MUTED),
            );
        }
        let next = if self.page == Page::Containers {
            containers::page(
                ui,
                &snapshot.containers,
                &mut self.container_search,
                &mut self.selected,
                self.dashboard.logs.as_ref(),
                self.dashboard.logs_read_at,
                resource_ready,
            )
        } else {
            images::page(ui, &snapshot.images, &mut self.image_search, resource_ready)
        };
        if let Some(next) = next {
            match next {
                ResourceEvent::Run(image) => {
                    if self.dialog.is_none() {
                        self.dialog = Some(Dialog::run(image));
                    } else if !self.form_pending {
                        self.form_in_background = false;
                    }
                }
                ResourceEvent::Apply(action) => {
                    self.operation_page = Some(self.page);
                    self.dashboard.perform(action);
                }
                ResourceEvent::ReadLogs(id) => self.dashboard.read_logs(id),
                ResourceEvent::ConfirmRemoval { name, id, action } => {
                    if self.dialog.is_none() {
                        self.dialog = Some(Dialog::Remove { name, id, action });
                    } else if !self.form_pending {
                        self.form_in_background = false;
                    }
                }
            }
        }
    }

    fn connect_prompt(&mut self, ui: &mut Ui) {
        card().show(ui, |ui| {
            ui.label(RichText::new("Connect to an engine").size(20.0).strong());
            ui.label("Check the connection settings and make sure the selected engine is running.");
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        self.dashboard.can_refresh(),
                        egui::Button::new("Retry connection"),
                    )
                    .clicked()
                {
                    self.dashboard.refresh();
                }
                if ui.button("Open connection settings").clicked() {
                    self.navigate(Page::Connection);
                }
            });
        });
    }

    fn exit_needs_confirmation(&self) -> bool {
        let Some(installed) = &self.installed else {
            return false;
        };
        cfg!(windows)
            && (self.connection != *installed
                || !self.dashboard.online
                || self.dashboard.snapshot.as_ref().is_none_or(|snapshot| {
                    snapshot.containers_error.is_some()
                        || snapshot.containers.iter().any(|container| {
                            matches!(
                                container.state.as_str(),
                                "running" | "paused" | "restarting"
                            )
                        })
                }))
    }

    fn confirm_exit(&mut self, ctx: &egui::Context) {
        if !self.allow_exit
            && ctx.input(|input| input.viewport().close_requested())
            && (self.exit_needs_confirmation() || self.dashboard.primary_busy())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_exit = true;
        }
        if !self.confirm_exit {
            return;
        }
        let dialog = egui::Modal::new(egui::Id::unique("exit_confirmation")).frame(card()).show(ctx, |ui| {
            ui.heading("Close rdocker Desktop?");
            if self.exit_needs_confirmation() {
                ui.label("Closing Desktop releases the managed WSL session. Containers may stop when WSL shuts down.");
            }
            if self.dashboard.primary_busy() {
                ui.label("An engine operation is running. Its result may be unknown after closing.");
            }
            ui.horizontal(|ui| (ui.button("Keep Desktop open").clicked(), ui.button("Close Desktop").clicked())).inner
        });
        let (keep_open, exit) = dialog.inner;
        if exit {
            self.allow_exit = true;
            self.confirm_exit = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if keep_open || dialog.should_close() {
            self.confirm_exit = false;
        }
    }

    fn render(&mut self, ui: &mut Ui) {
        self.poll_jobs();
        if self.page != Page::Connection
            && (self.dialog.is_none() || self.form_in_background)
            && !self.confirm_exit
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F5))
        {
            self.refresh_page();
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
        if !self.form_in_background
            && let Some(dialog) = self.dialog.take()
        {
            let images = self
                .dashboard
                .snapshot
                .as_ref()
                .map_or(&[][..], |snapshot| snapshot.images.as_slice());
            let progress = self.dashboard.job_details().and_then(|(_, _, line)| line);
            let environment = DialogEnvironment {
                images,
                connection: &self.connection,
                target_label: self.target_label(),
                progress: progress.as_deref(),
                can_cancel: self.dashboard.can_cancel_command(),
            };
            match dialog.show(
                ctx,
                self.form_pending,
                self.form_error.as_deref(),
                environment,
            ) {
                DialogResult::Open(dialog) => self.dialog = Some(dialog),
                DialogResult::Submitted(action, draft) => {
                    self.operation_page = Some(self.page);
                    self.form_error = None;
                    self.form_pending = draft.is_some();
                    self.dialog = draft;
                    self.dashboard.perform(action);
                }
                DialogResult::OpenPull(draft) => {
                    self.form_error = None;
                    self.return_to_run = Some(draft);
                    self.dialog = Some(Dialog::Pull(String::new()));
                }
                DialogResult::OpenCompose => {
                    self.form_error = None;
                    self.navigate(Page::Compose);
                }
                DialogResult::Background(dialog) => {
                    self.dialog = Some(dialog);
                    self.form_in_background = true;
                }
                DialogResult::StopCommand(dialog) => {
                    self.dialog = Some(dialog);
                    self.dashboard.cancel_command();
                }
                DialogResult::Closed => {
                    self.form_error = None;
                    self.dialog = self.return_to_run.take();
                }
            }
        }
        self.confirm_exit(ctx);
        if self.dashboard.busy().is_some() {
            ctx.request_repaint_after(Duration::from_millis(75));
        } else if self.dashboard.snapshot.is_some() {
            // Keep elapsed inventory, log, and Compose labels current while idle.
            ctx.request_repaint_after(Duration::from_secs(5));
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
            eframe::set_value(storage, RECENT_COMPOSE_KEY, &self.recent_compose);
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
                    ..Container::default()
                },
                Container {
                    id: "cafe".into(),
                    names: "web-worker".into(),
                    image: "nginx".into(),
                    state: "exited".into(),
                    ..Container::default()
                },
            ],
            images: vec![Image {
                repository: "alpine".into(),
                tag: "latest".into(),
                digest: "<none>".into(),
                size: "8MB".into(),
                ..Image::default()
            }],
            ..Snapshot::default()
        });
        Desktop {
            dashboard,
            connect: |_| Arc::new(TestEngine),
            connection: profile.clone(),
            draft: profile,
            installed: None,
            connection_error: None,
            connection_probe: None,
            persist: false,
            page,
            container_search: if page == Page::Containers {
                search.into()
            } else {
                String::new()
            },
            image_search: if page == Page::Images {
                search.into()
            } else {
                String::new()
            },
            selected: None,
            dialog: None,
            form_pending: false,
            form_in_background: false,
            form_error: None,
            return_to_run: None,
            operation_page: None,
            compose: compose::ComposeForm::default(),
            recent_compose: Vec::new(),
            confirm_exit: false,
            allow_exit: false,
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

    #[test]
    fn each_resource_page_remembers_its_filter() {
        let mut app = seeded_desktop(Page::Containers, "nginx");
        app.navigate(Page::Images);
        app.image_search = "alpine".into();
        app.navigate(Page::Containers);
        assert_eq!(app.container_search, "nginx");
        app.navigate(Page::Images);
        assert_eq!(app.image_search, "alpine");
    }

    #[test]
    fn background_pull_error_keeps_the_draft_on_another_page() {
        let mut app = seeded_desktop(Page::Images, "");
        let ctx = egui::Context::default();
        app.dialog = Some(Dialog::Pull("alpine:3".into()));
        app.form_pending = true;
        app.form_in_background = true;
        app.dashboard.perform(Action::Pull("alpine:3".into()));
        app.navigate(Page::Containers);

        settle(&mut app, &ctx);

        assert!(app.page == Page::Containers);
        assert!(app.form_in_background && !app.form_pending);
        assert_eq!(app.form_error.as_deref(), Some("test action failed"));
        assert!(matches!(app.dialog, Some(Dialog::Pull(ref image)) if image == "alpine:3"));
    }

    #[test]
    fn dirty_pull_survives_a_backdrop_click_and_accepts_enter_from_the_input() {
        let mut app = seeded_desktop(Page::Images, "");
        let ctx = egui::Context::default();
        app.dialog = Some(Dialog::Pull(String::new()));
        render_frame(&mut app, &ctx, 1150.0, vec![]);
        render_frame(
            &mut app,
            &ctx,
            1150.0,
            vec![egui::Event::Text("alpine:3".into())],
        );
        click(&mut app, &ctx, egui::pos2(10.0, 464.0));
        assert!(matches!(app.dialog, Some(Dialog::Pull(ref image)) if image == "alpine:3"));

        let output = render_frame(&mut app, &ctx, 1150.0, vec![]);
        let reference = painted_text(&output, "alpine:3").unwrap();
        click(&mut app, &ctx, reference);
        render_frame(
            &mut app,
            &ctx,
            1150.0,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        settle(&mut app, &ctx);
        assert_eq!(app.form_error.as_deref(), Some("test action failed"));
    }

    #[cfg(windows)]
    #[test]
    fn closing_with_managed_containers_prompts_before_releasing_wsl() {
        let mut app = seeded_desktop(Page::Containers, "");
        assert!(!app.exit_needs_confirmation());

        app.installed = Some(app.connection.clone());
        assert!(app.exit_needs_confirmation());

        app.dashboard.snapshot.as_mut().unwrap().containers[0].state = "exited".into();
        assert!(!app.exit_needs_confirmation());

        app.dashboard.online = false;
        assert!(app.exit_needs_confirmation());
    }

    #[test]
    fn compose_refresh_checks_the_selected_project_instead_of_inventory() {
        let mut app = seeded_desktop(Page::Compose, "");
        let project = ComposeProject::new("/qa/compose.yaml", "fixture").unwrap();
        app.compose.restore(Some(&project));
        app.refresh_page();
        let context = egui::Context::default();
        settle(&mut app, &context);
        assert!(app.dashboard.online);
        let output = app.dashboard.compose_outputs(&project).unwrap();
        assert_eq!(
            output.status.as_ref().unwrap().operation,
            ComposeOperation::Status
        );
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
                    image: "alpine:latest".into(),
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
                        ("alpine:latest", "test-name", "echo ready")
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
                ..Container::default()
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
                "Build and start",
                "View logs",
                "Preview removal",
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
