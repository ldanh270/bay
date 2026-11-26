use crate::engine::{Action, EngineClient, Snapshot};
use std::sync::{Arc, mpsc};

pub struct Dashboard {
    client: Arc<dyn EngineClient>,
    pub snapshot: Option<Snapshot>,
    pub online: bool,
    pub error: Option<String>,
    pub notice: Option<&'static str>,
    pub logs: Option<(String, String)>,
    pub busy: Option<&'static str>,
    result: Option<mpsc::Receiver<Result<Update, String>>>,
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
}

impl Dashboard {
    pub fn new(client: Arc<dyn EngineClient>) -> Self {
        Self {
            client,
            snapshot: None,
            online: false,
            error: None,
            notice: None,
            logs: None,
            busy: None,
            result: None,
        }
    }

    pub fn connect(&mut self, client: Arc<dyn EngineClient>) {
        *self = Self::new(client);
        self.refresh();
    }

    pub fn refresh(&mut self) {
        self.begin("Refreshing engine", |client| {
            Ok(Update::Inventory {
                snapshot: client.snapshot(),
                notice: None,
            })
        });
    }

    pub fn perform(&mut self, action: Action) {
        self.begin(action.description(), move |client| {
            client.perform(&action)?;
            Ok(Update::Inventory {
                snapshot: client.snapshot(),
                notice: Some(action.success()),
            })
        });
    }

    pub fn read_logs(&mut self, id: String) {
        self.begin("Reading container logs", move |client| {
            let text = client.logs(&id)?;
            Ok(Update::Logs { id, text })
        });
    }

    fn begin(
        &mut self,
        description: &'static str,
        op: impl FnOnce(&dyn EngineClient) -> Result<Update, String> + Send + 'static,
    ) {
        if self.result.is_some() {
            return;
        }
        let (sender, result) = mpsc::channel();
        let client = Arc::clone(&self.client);
        std::thread::spawn(move || {
            let _ = sender.send(op(client.as_ref()));
        });
        self.result = Some(result);
        self.busy = Some(description);
        self.error = None;
        self.notice = None;
    }

    pub fn poll(&mut self) {
        let Some(receiver) = self.result.as_ref() else {
            return;
        };
        let update = match receiver.try_recv() {
            Ok(update) => update,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The engine task ended unexpectedly.".into())
            }
        };
        self.result = None;
        self.busy = None;
        match update {
            Ok(Update::Inventory { snapshot, notice }) => {
                self.notice = notice;
                match snapshot {
                    Ok(snapshot) => {
                        self.online = true;
                        self.snapshot = Some(snapshot);
                    }
                    Err(error) => {
                        self.online = false;
                        self.error = Some(error);
                    }
                }
            }
            Ok(Update::Logs { id, text }) => self.logs = Some((id, text)),
            Err(error) => self.error = Some(error),
        }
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
    }

    fn complete(dashboard: &mut Dashboard) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while dashboard.busy.is_some() {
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
