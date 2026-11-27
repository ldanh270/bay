//! Background engine jobs and the cache displayed by the desktop views.

use crate::compose::{ComposeOperation, ComposeProject};
use crate::engine::{Action, EngineClient, Snapshot};
use std::sync::{Arc, mpsc};

/// Schedules engine calls off the UI thread and publishes their results on poll.
///
/// The dashboard accepts one pending job at a time so mutations and subsequent
/// inventory reads stay ordered. A failed connection probe leaves the active
/// engine and its inventory intact.
pub struct Dashboard {
    client: Arc<dyn EngineClient>,
    /// Latest successful inventory, kept on screen if refresh fails.
    pub snapshot: Option<Snapshot>,
    /// Whether the engine responded to the latest inventory read.
    pub online: bool,
    /// Failure to query the active engine, independent of the last operation.
    pub error: Option<String>,
    pub operation_error: Option<String>,
    /// Confirmation from the latest successful mutation.
    pub notice: Option<&'static str>,
    /// Most recently fetched container ID and its output.
    pub logs: Option<(String, Result<String, String>)>,
    /// Most recent Compose result, keyed by its project.
    pub compose_output: Option<(ComposeProject, Result<String, String>)>,
    pub connection_result: Option<Result<(), String>>,
    pub form_result: Option<Result<(), String>>,
    pending: Option<PendingJob>,
}

struct PendingJob {
    description: &'static str,
    result: mpsc::Receiver<Update>,
}

enum Update {
    Inventory(Result<Snapshot, String>),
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
        output: Result<String, String>,
        snapshot: Option<Result<Snapshot, String>>,
    },
}

impl Dashboard {
    /// Starts with an empty view and the supplied engine client.
    pub fn new(client: Arc<dyn EngineClient>) -> Self {
        Self {
            client,
            snapshot: None,
            online: false,
            error: None,
            operation_error: None,
            notice: None,
            logs: None,
            compose_output: None,
            connection_result: None,
            form_result: None,
            pending: None,
        }
    }

    /// Tests a candidate engine before replacing the active connection.
    pub fn probe_connection(&mut self, client: Arc<dyn EngineClient>) {
        self.begin("Testing connection", move |_| Update::Connection {
            snapshot: client.snapshot(),
            client,
        });
    }

    /// Returns the user-visible description of the current job, if any.
    pub fn busy(&self) -> Option<&'static str> {
        self.pending.as_ref().map(|job| job.description)
    }

    /// Schedules an inventory read when no other job is pending.
    pub fn refresh(&mut self) {
        self.begin("Refreshing engine", |client| {
            Update::Inventory(client.inventory())
        });
    }

    /// Reconciles inventory even after an error, since a mutation may have
    /// changed resources before its CLI process timed out or returned a failure.
    pub fn perform(&mut self, action: Action) {
        let (description, notice) = feedback(&action);
        let form = matches!(&action, Action::Pull(_) | Action::Run { .. });
        self.begin(description, move |client| {
            let result = client.perform(&action);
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
        self.begin("Reading container logs", move |client| Update::Logs {
            output: client.logs(&id),
            id,
        });
    }

    /// Runs one Compose operation and refreshes inventory after mutations.
    pub fn compose(&mut self, project: ComposeProject, operation: ComposeOperation) {
        self.begin("Running Compose", move |client| {
            let output = client.compose(&project, operation);
            let snapshot = operation.changes_resources().then(|| client.inventory());
            Update::Compose {
                project,
                output,
                snapshot,
            }
        });
    }

    fn begin(
        &mut self,
        description: &'static str,
        op: impl FnOnce(&dyn EngineClient) -> Update + Send + 'static,
    ) {
        if self.pending.is_some() {
            return;
        }
        let (sender, result) = mpsc::channel();
        let client = Arc::clone(&self.client);
        std::thread::spawn(move || {
            let _ = sender.send(op(client.as_ref()));
        });
        self.pending = Some(PendingJob {
            description,
            result,
        });
        self.operation_error = None;
        self.notice = None;
    }

    /// Applies a completed result without waiting for the worker.
    pub fn poll(&mut self) {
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
            Some(Update::Inventory(snapshot)) => self.apply_inventory(snapshot),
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
            Some(Update::Logs { id, output }) => self.logs = Some((id, output)),
            Some(Update::Compose {
                project,
                output,
                snapshot,
            }) => {
                if let Some(snapshot) = snapshot {
                    self.apply_inventory(snapshot);
                }
                self.compose_output = Some((project, output));
            }
            None => self.operation_error = Some("The engine task ended unexpectedly.".into()),
        }
    }

    fn apply_inventory(&mut self, snapshot: Result<Snapshot, String>) {
        self.online = snapshot.is_ok();
        match snapshot {
            Ok(mut snapshot) => {
                self.error = None;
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
        assert_eq!(
            dashboard.compose_output,
            Some((project.clone(), Ok("test-project: started".into())))
        );

        dashboard.compose(project.clone(), ComposeOperation::Down);
        complete(&mut dashboard);
        assert!(!dashboard.snapshot.as_ref().unwrap().containers[0].is_running());
        assert!(dashboard.error.is_none());
        assert_eq!(
            dashboard.compose_output,
            Some((project, Err("network cleanup failed".into())))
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
}
