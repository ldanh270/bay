//! Background engine jobs and the cache displayed by the desktop views.

use crate::compose::{ComposeOperation, ComposeOutput, ComposeOutputs, ComposeProject};
use crate::engine::{Action, EngineClient, Snapshot};
use crate::process::Progress;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime};

/// Schedules engine calls off the UI thread and publishes their results on poll.
///
/// Mutations stay ordered. A concurrent manual refresh is discarded when a
/// mutation reconciles inventory or a connection probe switches the engine.
pub struct Dashboard {
    client: Arc<dyn EngineClient>,
    /// Latest successful inventory, kept on screen if refresh fails.
    pub snapshot: Option<Snapshot>,
    pub containers_updated_at: Option<SystemTime>,
    pub images_updated_at: Option<SystemTime>,
    /// Whether the engine responded to the latest inventory read.
    pub online: bool,
    /// Failure to query the active engine, independent of the last operation.
    pub error: Option<String>,
    pub operation_error: Option<String>,
    /// Confirmation from the latest successful mutation.
    pub notice: Option<&'static str>,
    /// Most recently fetched container ID and its output.
    pub logs: Option<(String, Result<String, String>)>,
    pub logs_read_at: Option<SystemTime>,
    compose_outputs: Vec<(ComposeProject, ComposeOutputs)>,
    pub connection_result: Option<Result<(), String>>,
    pub form_result: Option<Result<(), String>>,
    pending: Option<PendingJob>,
    refresh_result: Option<mpsc::Receiver<Result<Snapshot, String>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JobKind {
    Connection,
    Engine,
    Cancellable,
}

struct PendingJob {
    description: &'static str,
    subject: String,
    kind: JobKind,
    started: Instant,
    progress: Progress,
    result: mpsc::Receiver<Update>,
}

enum Update {
    Connection {
        client: Arc<dyn EngineClient>,
        snapshot: Result<Snapshot, String>,
    },
    Action {
        snapshot: Result<Snapshot, String>,
        result: Result<(), String>,
        notice: &'static str,
        form: bool,
    },
    Logs {
        id: String,
        output: Result<String, String>,
    },
    Compose {
        project: ComposeProject,
        output: ComposeOutput,
        snapshot: Option<Result<Snapshot, String>>,
    },
}

impl Dashboard {
    /// Starts with an empty view and the supplied engine client.
    pub fn new(client: Arc<dyn EngineClient>) -> Self {
        Self {
            client,
            snapshot: None,
            containers_updated_at: None,
            images_updated_at: None,
            online: false,
            error: None,
            operation_error: None,
            notice: None,
            logs: None,
            logs_read_at: None,
            compose_outputs: Vec::new(),
            connection_result: None,
            form_result: None,
            pending: None,
            refresh_result: None,
        }
    }

    /// Tests a candidate engine before replacing the active connection.
    pub fn probe_connection(&mut self, client: Arc<dyn EngineClient>, target: String) {
        self.begin(
            "Testing connection",
            target,
            JobKind::Connection,
            move |_, _| Update::Connection {
                snapshot: client.snapshot(),
                client,
            },
        );
    }

    /// Returns the user-visible description of the current job, if any.
    pub fn busy(&self) -> Option<&'static str> {
        self.pending
            .as_ref()
            .map(|job| job.description)
            .or(self.refreshing().then_some("Refreshing inventory"))
    }

    pub fn primary_busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn refreshing(&self) -> bool {
        self.refresh_result.is_some()
    }

    pub fn can_refresh(&self) -> bool {
        !self.refreshing()
            && self
                .pending
                .as_ref()
                .is_none_or(|job| job.kind != JobKind::Connection)
    }

    pub fn job_details(&self) -> Option<(&str, Duration, Option<String>)> {
        let job = self.pending.as_ref()?;
        Some((&job.subject, job.started.elapsed(), job.progress.latest()))
    }

    pub fn can_cancel_command(&self) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|job| job.progress.can_cancel())
    }

    pub fn cancel_command(&self) {
        if let Some(job) = &self.pending {
            job.progress.request_cancel();
        }
    }

    pub fn compose_outputs(&self, project: &ComposeProject) -> Option<&ComposeOutputs> {
        self.compose_outputs
            .iter()
            .find(|(owner, _)| owner == project)
            .map(|(_, results)| results)
    }

    /// Reads inventory independently of an active mutation on the same engine.
    pub fn refresh(&mut self) {
        if !self.can_refresh() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let client = Arc::clone(&self.client);
        std::thread::spawn(move || {
            let _ = sender.send(client.inventory());
        });
        self.refresh_result = Some(receiver);
        if !self.primary_busy() {
            self.notice = None;
            self.operation_error = None;
        }
    }

    /// Reconciles inventory even after an error, since a mutation may have
    /// changed resources before its CLI process timed out or returned a failure.
    pub fn perform(&mut self, action: Action) {
        let (description, notice) = feedback(&action);
        let form = matches!(&action, Action::Pull(_) | Action::Run { .. });
        let kind = if matches!(&action, Action::Pull(_)) {
            JobKind::Cancellable
        } else {
            JobKind::Engine
        };
        let subject = match &action {
            Action::Run { image, .. } | Action::Pull(image) | Action::RemoveImage(image) => {
                image.clone()
            }
            Action::Start(id)
            | Action::Stop(id)
            | Action::Restart(id)
            | Action::RemoveContainer(id)
            | Action::RemoveUntaggedImage(id) => id.chars().take(12).collect(),
        };
        self.begin(description, subject, kind, move |client, progress| {
            let result = client.perform_with_progress(&action, progress);
            Update::Action {
                snapshot: client.inventory(),
                result,
                notice,
                form,
            }
        });
    }

    /// Schedules an output read whose result is keyed by the container ID.
    pub fn read_logs(&mut self, id: String) {
        let subject = id.chars().take(12).collect();
        self.begin(
            "Reading container logs",
            subject,
            JobKind::Engine,
            move |client, _| Update::Logs {
                output: client.logs(&id),
                id,
            },
        );
    }

    /// Runs one Compose operation and refreshes inventory after mutations.
    pub fn compose(&mut self, project: ComposeProject, operation: ComposeOperation) {
        let description = match operation {
            ComposeOperation::Up => "Starting Compose services",
            ComposeOperation::BuildUp => "Building and starting Compose services",
            ComposeOperation::Stop => "Stopping Compose services",
            ComposeOperation::Restart => "Restarting Compose services",
            ComposeOperation::Down => "Removing Compose resources",
            ComposeOperation::Status => "Checking Compose project",
            ComposeOperation::Logs => "Reading Compose logs",
        };
        let kind = if matches!(operation, ComposeOperation::Up | ComposeOperation::BuildUp) {
            JobKind::Cancellable
        } else {
            JobKind::Engine
        };
        self.begin(
            description,
            project.file().into(),
            kind,
            move |client, progress| {
                let result = client.compose_with_progress(&project, operation, progress);
                let completed_at = SystemTime::now();
                let snapshot = operation.changes_resources().then(|| client.inventory());
                Update::Compose {
                    project,
                    output: ComposeOutput {
                        operation,
                        completed_at,
                        result,
                    },
                    snapshot,
                }
            },
        );
    }

    fn begin(
        &mut self,
        description: &'static str,
        subject: String,
        kind: JobKind,
        op: impl FnOnce(&dyn EngineClient, &Progress) -> Update + Send + 'static,
    ) {
        if self.busy().is_some() {
            return;
        }
        let (sender, result) = mpsc::channel();
        let client = Arc::clone(&self.client);
        let progress = Progress::new(kind == JobKind::Cancellable);
        let publisher = progress.clone();
        std::thread::spawn(move || {
            let _ = sender.send(op(client.as_ref(), &publisher));
        });
        self.pending = Some(PendingJob {
            description,
            subject,
            kind,
            started: Instant::now(),
            progress,
            result,
        });
        self.operation_error = None;
        self.notice = None;
    }

    /// Applies a completed result without waiting for the worker.
    pub fn poll(&mut self) {
        self.poll_primary();
        let Some(refresh) = &self.refresh_result else {
            return;
        };
        let snapshot = match refresh.try_recv() {
            Ok(snapshot) => snapshot,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The inventory request ended unexpectedly.".into())
            }
        };
        self.refresh_result = None;
        self.apply_inventory(snapshot);
    }

    fn poll_primary(&mut self) {
        let Some(job) = self.pending.as_ref() else {
            return;
        };
        let update = match job.result.try_recv() {
            Ok(update) => Some(update),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => None,
        };
        self.pending = None;
        match update {
            Some(Update::Connection { client, snapshot }) => match snapshot {
                Ok(snapshot) => {
                    *self = Self::new(client);
                    self.apply_inventory(Ok(snapshot));
                    self.connection_result = Some(Ok(()));
                }
                Err(error) => self.connection_result = Some(Err(error)),
            },
            Some(Update::Action {
                snapshot,
                result,
                notice,
                form,
            }) => {
                self.refresh_result = None;
                self.apply_inventory(snapshot);
                if result.is_ok() {
                    self.notice = Some(notice);
                }
                if form {
                    self.form_result = Some(result);
                } else {
                    self.operation_error = result.err();
                }
            }
            Some(Update::Logs { id, output }) => {
                self.logs_read_at = output.is_ok().then(SystemTime::now);
                self.logs = Some((id, output));
            }
            Some(Update::Compose {
                project,
                output,
                snapshot,
            }) => {
                if let Some(snapshot) = snapshot {
                    self.refresh_result = None;
                    self.apply_inventory(snapshot);
                }
                let mut results = self
                    .compose_outputs
                    .iter()
                    .position(|(owner, _)| *owner == project)
                    .map(|index| self.compose_outputs.remove(index).1)
                    .unwrap_or_default();
                results.record(output);
                self.compose_outputs
                    .insert(0, (project.unconfirmed(), results));
                self.compose_outputs.truncate(8);
            }
            None => self.operation_error = Some("The engine task ended unexpectedly.".into()),
        }
    }

    fn apply_inventory(&mut self, snapshot: Result<Snapshot, String>) {
        self.online = snapshot.is_ok();
        match snapshot {
            Ok(mut snapshot) => {
                self.error = None;
                if snapshot.containers_error.is_none() {
                    self.containers_updated_at = Some(SystemTime::now());
                }
                if snapshot.images_error.is_none() {
                    self.images_updated_at = Some(SystemTime::now());
                }
                if let Some(previous) = self.snapshot.take() {
                    if snapshot.containers_error.is_some() {
                        snapshot.containers = previous.containers;
                    }
                    if snapshot.images_error.is_some() {
                        snapshot.images = previous.images;
                    }
                }
                self.snapshot = Some(snapshot);
            }
            Err(error) => self.error = Some(error),
        }
    }
}

fn feedback(action: &Action) -> (&'static str, &'static str) {
    match action {
        Action::Start(_) => ("Starting container", "Container started."),
        Action::Stop(_) => ("Stopping container", "Container stopped."),
        Action::Restart(_) => ("Restarting container", "Container restarted."),
        Action::RemoveContainer(_) => ("Removing container", "Container removed."),
        Action::Pull(_) => ("Pulling image", "Image pulled."),
        Action::RemoveImage(_) => ("Removing image", "Image removed."),
        Action::RemoveUntaggedImage(_) => ("Removing untagged image", "Untagged image removed."),
        Action::Run { .. } => ("Running container", "Container created."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Container;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    struct TestEngine(Mutex<Result<bool, String>>);

    impl EngineClient for TestEngine {
        fn snapshot(&self) -> Result<Snapshot, String> {
            let running = self.0.lock().unwrap().clone()?;
            Ok(Snapshot {
                version: "test".into(),
                containers: vec![Container {
                    id: "test-id".into(),
                    names: "test-container".into(),
                    image: "alpine".into(),
                    state: if running { "running" } else { "exited" }.into(),
                    ..Container::default()
                }],
                images: Vec::new(),
                ..Snapshot::default()
            })
        }

        fn perform(&self, action: &Action) -> Result<(), String> {
            let running = match action {
                Action::Start(id) | Action::Restart(id) if id == "test-id" => true,
                Action::Stop(id) if id == "test-id" => false,
                Action::Stop(id) if id == "timeout-test" => {
                    *self.0.lock().unwrap() = Ok(false);
                    return Err("CLI timed out".into());
                }
                _ => return Err("Unexpected action".into()),
            };
            *self.0.lock().unwrap() = Ok(running);
            Ok(())
        }

        fn logs(&self, id: &str) -> Result<String, String> {
            Ok(format!("{id}: ready"))
        }

        fn compose(
            &self,
            project: &ComposeProject,
            operation: ComposeOperation,
        ) -> Result<String, String> {
            match operation {
                ComposeOperation::BuildUp => *self.0.lock().unwrap() = Ok(true),
                ComposeOperation::Down => {
                    *self.0.lock().unwrap() = Ok(false);
                    return Err("network cleanup failed".into());
                }
                _ => return Err("Unexpected Compose operation".into()),
            }
            Ok(format!("{}: started", project.name()))
        }
    }

    fn complete(dashboard: &mut Dashboard) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while dashboard.busy().is_some() {
            assert!(Instant::now() < deadline, "background job did not complete");
            dashboard.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn actions_refresh_container_state_and_logs_belong_to_the_requested_id() {
        let mut dashboard = Dashboard::new(Arc::new(TestEngine(Mutex::new(Ok(true)))));
        dashboard.refresh();
        complete(&mut dashboard);
        assert!(dashboard.online);
        dashboard.perform(Action::Stop("test-id".into()));
        complete(&mut dashboard);
        assert!(!dashboard.snapshot.as_ref().unwrap().containers[0].is_running());
        dashboard.perform(Action::Restart("test-id".into()));
        complete(&mut dashboard);
        assert!(dashboard.snapshot.as_ref().unwrap().containers[0].is_running());
        dashboard.read_logs("test-id".into());
        complete(&mut dashboard);
        assert_eq!(
            dashboard.logs,
            Some(("test-id".into(), Ok("test-id: ready".into())))
        );
    }

    #[test]
    fn compose_refreshes_after_success_and_partial_failure() {
        let mut dashboard = Dashboard::new(Arc::new(TestEngine(Mutex::new(Ok(false)))));
        let project = ComposeProject::new("/work/compose.yaml", "test-project").unwrap();
        dashboard.compose(project.clone(), ComposeOperation::BuildUp);
        complete(&mut dashboard);
        assert!(dashboard.snapshot.as_ref().unwrap().containers[0].is_running());
        let output = dashboard.compose_outputs(&project).unwrap();
        assert_eq!(
            output.operation.as_ref().unwrap().result.as_deref(),
            Ok("test-project: started")
        );

        dashboard.compose(project.clone(), ComposeOperation::Down);
        complete(&mut dashboard);
        assert!(!dashboard.snapshot.as_ref().unwrap().containers[0].is_running());
        assert!(dashboard.error.is_none());
        let output = dashboard.compose_outputs(&project).unwrap();
        assert_eq!(
            output
                .operation
                .as_ref()
                .unwrap()
                .result
                .as_ref()
                .unwrap_err(),
            "network cleanup failed"
        );
    }

    #[test]
    fn failed_refresh_marks_cached_inventory_offline_and_later_refresh_recovers() {
        let engine = Arc::new(TestEngine(Mutex::new(Ok(true))));
        let mut dashboard = Dashboard::new(engine.clone());
        dashboard.refresh();
        complete(&mut dashboard);
        *engine.0.lock().unwrap() = Err("socket closed".into());
        dashboard.refresh();
        complete(&mut dashboard);
        assert!(!dashboard.online);
        assert!(dashboard.snapshot.is_some());
        assert_eq!(dashboard.error.as_deref(), Some("socket closed"));
        *engine.0.lock().unwrap() = Ok(false);
        dashboard.refresh();
        complete(&mut dashboard);
        assert!(dashboard.online);
        assert!(dashboard.error.is_none());
    }

    #[test]
    fn mutation_error_still_reconciles_inventory() {
        let mut dashboard = Dashboard::new(Arc::new(TestEngine(Mutex::new(Ok(true)))));
        dashboard.refresh();
        complete(&mut dashboard);
        dashboard.perform(Action::Stop("timeout-test".into()));
        complete(&mut dashboard);
        assert!(!dashboard.snapshot.as_ref().unwrap().containers[0].is_running());
    }

    #[test]
    fn unreadable_images_keep_the_engine_online_and_preserve_only_the_failed_list() {
        use crate::engine::Image;

        let engine = TestEngine(Mutex::new(Ok(false)));
        let cached = TestEngine(Mutex::new(Ok(true)));
        let mut dashboard = Dashboard::new(Arc::new(TestEngine(Mutex::new(Ok(true)))));
        let mut previous = cached.snapshot().unwrap();
        previous.images = vec![Image {
            repository: "alpine".into(),
            tag: "latest".into(),
            digest: "<none>".into(),
            size: "8 MB".into(),
            ..Image::default()
        }];
        dashboard.apply_inventory(Ok(previous));
        let mut partial = engine.snapshot().unwrap();
        partial.images_error = Some("image listing failed".into());
        dashboard.apply_inventory(Ok(partial));
        assert!(dashboard.online && dashboard.error.is_none());
        let snapshot = dashboard.snapshot.as_ref().unwrap();
        assert!(!snapshot.containers[0].is_running());
        assert_eq!(snapshot.images[0].repository, "alpine");
        assert_eq!(
            snapshot.images_error.as_deref(),
            Some("image listing failed")
        );
        dashboard.apply_inventory(engine.snapshot());
        let recovered = dashboard.snapshot.as_ref().unwrap();
        assert!(recovered.images.is_empty());
        assert!(recovered.images_error.is_none());
    }

    #[test]
    fn inventory_can_refresh_while_a_mutation_is_running() {
        let engine = Arc::new(TestEngine(Mutex::new(Ok(true))));
        let mut dashboard = Dashboard::new(engine);
        let (release, paused) = mpsc::channel();
        dashboard.begin(
            "Working",
            "test container".into(),
            JobKind::Engine,
            move |client, _| {
                paused.recv_timeout(Duration::from_secs(2)).unwrap();
                Update::Action {
                    snapshot: client.inventory(),
                    result: Ok(()),
                    notice: "Completed",
                    form: false,
                }
            },
        );
        assert!(dashboard.can_refresh());
        dashboard.refresh();
        let deadline = Instant::now() + Duration::from_secs(2);
        while dashboard.refreshing() {
            assert!(Instant::now() < deadline, "refresh waited for the mutation");
            dashboard.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(dashboard.primary_busy());
        assert!(dashboard.snapshot.is_some());
        release.send(()).unwrap();
        complete(&mut dashboard);
    }
}
