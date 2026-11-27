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
#[derive(Debug)]
pub struct Container {
    /// Full ID used for lifecycle operations.
    pub id: String,
    /// User-visible container names.
    pub names: String,
    /// Image reference used when the container was created.
    pub image: String,
    /// Lifecycle state reported by the engine.
    pub state: String,
}

impl Container {
    /// Indicates whether the engine currently reports the container as running.
    pub fn is_running(&self) -> bool {
        self.state == "running"
    }
}

/// One local image reference and its display size.
#[derive(Debug)]
pub struct Image {
    /// Repository name, or `<none>` for an unaddressable row.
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
        if self.repository == "<none>" {
            return None;
        }
        if self.tag != "<none>" {
            return Some(format!("{}:{}", self.repository, self.tag));
        }
        (self.digest != "<none>").then(|| format!("{}@{}", self.repository, self.digest))
    }
}

/// Inventory from a reachable engine. Each resource list can fail independently.
#[derive(Default)]
pub struct Snapshot {
    /// Engine version reported by the CLI.
    pub version: String,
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
    /// Reads recent container output for the supplied full container ID.
    fn logs(&self, id: &str) -> Result<String, String>;
    /// Runs one Compose operation using the same connection as the inventory.
    fn compose(
        &self,
        project: &ComposeProject,
        operation: ComposeOperation,
    ) -> Result<String, String>;
}
