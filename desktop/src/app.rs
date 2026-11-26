//! Background engine jobs and the cache displayed by the desktop views.

use crate::compose::{ComposeOperation, ComposeProject};
use crate::engine::{Action, EngineClient, Snapshot};
use std::sync::{Arc, mpsc};

/// Schedules engine calls off the UI thread and publishes their results on poll.
///
/// The dashboard accepts one pending job at a time so mutations and subsequent
/// inventory reads stay ordered. Reconnecting drops results from the old target.
pub struct Dashboard {
    client: Arc<dyn EngineClient>,
    /// Latest successful inventory, kept on screen if refresh fails.
    pub snapshot: Option<Snapshot>,
    /// Whether the latest inventory read succeeded.
    pub online: bool,
    /// Latest operation or connection error.
    pub error: Option<String>,
    /// Confirmation from the latest successful mutation.
    pub notice: Option<&'static str>,
    /// Most recently fetched container ID and its output.
    pub logs: Option<(String, String)>,
    /// Most recent Compose output, keyed by its project.
    pub compose_output: Option<(ComposeProject, String)>,
    pending: Option<PendingJob>,
}

struct PendingJob {
    description: &'static str,
    result: mpsc::Receiver<Result<Update, String>>,
}

enum Update {
    Inventory {
        snapshot: Result<Snapshot, String>,
        notice: Option<&'static str>,
    },
    Logs {
        id: String,
        text: String,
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
            notice: None,
            logs: None,
            compose_output: None,
            pending: None,
        }
    }

    /// Resets resource and log state before fetching from a new connection.
    pub fn connect(&mut self, client: Arc<dyn EngineClient>) {
        *self = Self::new(client);
        self.refresh();
    }

    /// Returns the user-visible description of the current job, if any.
    pub fn busy(&self) -> Option<&'static str> {
        self.pending.as_ref().map(|job| job.description)
    }

    /// Schedules an inventory read when no other job is pending.
    pub fn refresh(&mut self) {
        self.begin("Refreshing engine", |client| {
            Ok(Update::Inventory {
                snapshot: client.snapshot(),
                notice: None,
            })
        });
    }

    /// Schedules a mutation followed by an inventory read on success.
    pub fn perform(&mut self, action: Action) {
        let (description, notice) = feedback(&action);
        self.begin(description, move |client| {
            client.perform(&action)?;
            Ok(Update::Inventory {
                snapshot: client.snapshot(),
                notice: Some(notice),
            })
        });
    }

    /// Schedules an output read whose result is keyed by the container ID.
    pub fn read_logs(&mut self, id: String) {
        self.begin("Reading container logs", move |client| {
            let text = client.logs(&id)?;
            Ok(Update::Logs { id, text })
        });
    }

    /// Runs one Compose operation and refreshes inventory after mutations.
    pub fn compose(&mut self, project: ComposeProject, operation: ComposeOperation) {
        if self.pending.is_some() {
            return;
        }
        self.compose_output = None;
        self.begin("Running Compose", move |client| {
            let output = client.compose(&project, operation);
            let snapshot = operation.changes_resources().then(|| client.snapshot());
            Ok(Update::Compose {
                project,
                output,
                snapshot,
            })
        });
    }

    fn begin(
        &mut self,
        description: &'static str,
        op: impl FnOnce(&dyn EngineClient) -> Result<Update, String> + Send + 'static,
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
        self.error = None;
        self.notice = None;
    }

    /// Applies a completed result without waiting for the worker.
    pub fn poll(&mut self) {
        let Some(job) = self.pending.as_ref() else {
            return;
        };
        let update = match job.result.try_recv() {
            Ok(update) => update,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The engine task ended unexpectedly.".into())
            }
        };
        self.pending = None;
        match update {
            Ok(Update::Inventory { snapshot, notice }) => {
                self.notice = notice;
                self.apply_inventory(snapshot);
            }
            Ok(Update::Logs { id, text }) => self.logs = Some((id, text)),
            Ok(Update::Compose {
                project,
                output,
                snapshot,
            }) => {
                if let Some(snapshot) = snapshot {
                    self.apply_inventory(snapshot);
                }
                match output {
                    Ok(text) => self.compose_output = Some((project, text)),
                    Err(error) => self.error = Some(error),
                }
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn apply_inventory(&mut self, snapshot: Result<Snapshot, String>) {
        self.online = snapshot.is_ok();
        match snapshot {
            Ok(snapshot) => self.snapshot = Some(snapshot),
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
            })
        }

        fn perform(&self, action: &Action) -> Result<(), String> {
            let running = match action {
                Action::Start(id) | Action::Restart(id) if id == "test-id" => true,
                Action::Stop(id) if id == "test-id" => false,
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
            Some(("test-id".into(), "test-id: ready".into()))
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
            Some((project.clone(), "test-project: started".into()))
        );

        dashboard.compose(project, ComposeOperation::Down);
        complete(&mut dashboard);
        assert!(!dashboard.snapshot.as_ref().unwrap().containers[0].is_running());
        assert_eq!(dashboard.error.as_deref(), Some("network cleanup failed"));
        assert!(dashboard.compose_output.is_none());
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
}
