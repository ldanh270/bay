//! Engine operations and resource data shared by the application and adapters.

use crate::compose::{ComposeOperation, ComposeProject};
use serde::{Deserialize, Serialize};

/// User-selectable location of the local engine and its command-line client.
#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Connection {
    /// WSL distribution. An empty value uses the system default.
    pub distro: String,
    /// WSL user. An empty value uses the distribution's default user.
    pub user: String,
    /// `rdocker` executable name or absolute path on the engine host.
    pub client: String,
    /// Optional override for the Docker CLI launched by `rdocker`.
    pub docker_cli: String,
    /// Absolute Unix socket path. An empty value lets `rdocker` pick its default.
    pub socket: String,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            distro: String::new(),
            user: String::new(),
            client: "rdocker".to_owned(),
            docker_cli: String::new(),
            socket: String::new(),
        }
    }
}

impl Connection {
    /// Checks command names and socket syntax without contacting the engine.
    ///
    /// # Errors
    ///
    /// Returns an explanation suitable for the connection form when a required
    /// executable is missing or an option has an invalid shape.
    pub fn validate(&self) -> Result<(), String> {
        if self.client.is_empty() || self.client.starts_with('-') {
            return Err("Enter the rdocker executable name or its absolute path.".into());
        }
        if self.distro.starts_with('-') || self.user.starts_with('-') {
            return Err("Enter a WSL distro and user name without leading dashes.".into());
        }
        if !self.socket.is_empty() && !self.socket.starts_with('/') {
            return Err(
                "Enter an absolute Unix socket path, such as /run/user/1000/rdocker.sock.".into(),
            );
        }
        Ok(())
    }
}

/// A container listed by the engine, keyed by its full ID.
#[derive(Debug, Default)]
pub struct Container {
    /// Full ID used for lifecycle operations.
    pub id: String,
    /// User-visible container names.
    pub names: String,
    /// Image reference used when the container was created.
    pub image: String,
    /// Lifecycle state reported by the engine.
    pub state: String,
    /// Human-readable state, including uptime, health or exit code when available.
    pub status: String,
    /// Published and exposed ports reported by the engine.
    pub ports: String,
    /// Exit code obtained from inspecting the stopped container, when available.
    pub inspected_exit_code: Option<i32>,
    /// Runtime error or OOM detail provided by the engine.
    pub stop_reason: String,
}

impl Container {
    /// Indicates whether the engine currently reports the container as running.
    pub fn is_running(&self) -> bool {
        self.state == "running"
    }

    /// Current health when the engine advertises a health check in its status.
    pub fn health(&self) -> Option<&'static str> {
        if self.status.contains("(unhealthy)") {
            Some("Unhealthy")
        } else if self.status.contains("(health: starting)") {
            Some("Starting")
        } else if self.status.contains("(healthy)") {
            Some("Healthy")
        } else {
            None
        }
    }

    /// Most recent exit code, when included in the listed status.
    pub fn exit_code(&self) -> Option<i32> {
        self.inspected_exit_code.or_else(|| {
            let (_, suffix) = self.status.split_once('(')?;
            suffix.split_once(')')?.0.parse().ok()
        })
    }
}

/// One local image reference and its display size.
#[derive(Debug, Default)]
pub struct Image {
    /// Full content ID reported by the engine.
    pub id: String,
    /// Repository name, or `<none>` for an untagged row.
    pub repository: String,
    /// Tag, or `<none>` for a digest-only row.
    pub tag: String,
    /// Registry digest, or `<none>` when unavailable.
    pub digest: String,
    /// Human-readable size reported by the client.
    pub size: String,
}

impl Image {
    /// Builds a CLI argument for this row, preferring its tag to its digest.
    pub fn reference(&self) -> Option<String> {
        if self.repository.is_empty() || self.repository == "<none>" {
            return None;
        }
        if !self.tag.is_empty() && self.tag != "<none>" {
            return Some(format!("{}:{}", self.repository, self.tag));
        }
        (!self.digest.is_empty() && self.digest != "<none>")
            .then(|| format!("{}@{}", self.repository, self.digest))
    }

    /// Uses a full content ID for a local image without a named reference.
    pub fn local_reference(&self) -> Option<String> {
        self.reference()
            .or_else(|| self.full_id().map(str::to_owned))
    }

    /// Rejects abbreviated IDs or placeholders before addressing an untagged image.
    pub fn full_id(&self) -> Option<&str> {
        let hex = self.id.strip_prefix("sha256:").unwrap_or(&self.id);
        (hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then_some(self.id.as_str())
    }
}

/// Inventory from a reachable engine. Each resource list can fail independently.
#[derive(Default)]
pub struct Snapshot {
    /// Engine version reported by the CLI.
    pub version: String,
    /// Name reported by the server's platform metadata.
    pub engine_name: String,
    /// Running and stopped containers in engine order.
    pub containers: Vec<Container>,
    /// Image references, including separate rows for multiple tags.
    pub images: Vec<Image>,
    pub containers_error: Option<String>,
    pub images_error: Option<String>,
}

/// A requested change to a container or image.
pub enum Action {
    /// Starts a stopped container by ID.
    Start(String),
    /// Stops a running container by ID using the engine's stop policy.
    Stop(String),
    /// Restarts an existing container by ID.
    Restart(String),
    /// Removes a stopped container by ID.
    RemoveContainer(String),
    /// Retrieves an image from a registry by reference.
    Pull(String),
    /// Removes a local image reference.
    RemoveImage(String),
    /// Removes an untagged image by full ID after checking that it is still dangling.
    RemoveUntaggedImage(String),
    /// Starts a detached container from a local image with isolated networking.
    Run {
        /// Reference resolved against locally available images.
        image: String,
        /// Optional container name. An empty value requests an engine-generated name.
        name: String,
        /// Optional command for `/bin/sh` inside the container.
        command: String,
    },
}

/// Blocking engine operations. Callers run these on a worker thread.
///
/// Implementations return displayable diagnostics for connection, protocol and
/// engine failures. An action may succeed even if a later inventory read fails.
pub trait EngineClient: Send + Sync {
    /// Checks that the engine version and both current resource lists can be read.
    fn snapshot(&self) -> Result<Snapshot, String>;
    /// Reads inventory for the dashboard, allowing a partially available list.
    fn inventory(&self) -> Result<Snapshot, String> {
        self.snapshot()
    }
    /// Applies one requested resource change.
    fn perform(&self, action: &Action) -> Result<(), String>;
    /// Applies a resource change and reports progress when supported.
    fn perform_with_progress(
        &self,
        action: &Action,
        _progress: &crate::process::Progress,
    ) -> Result<(), String> {
        self.perform(action)
    }
    /// Reads recent container output for the supplied full container ID.
    fn logs(&self, id: &str) -> Result<String, String>;
    /// Runs one Compose operation using the same connection as the inventory.
    fn compose(
        &self,
        project: &ComposeProject,
        operation: ComposeOperation,
    ) -> Result<String, String>;
    /// Runs a Compose operation and reports progress when supported.
    fn compose_with_progress(
        &self,
        project: &ComposeProject,
        operation: ComposeOperation,
        _progress: &crate::process::Progress,
    ) -> Result<String, String> {
        self.compose(project, operation)
    }
}
