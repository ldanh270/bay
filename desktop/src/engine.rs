use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Connection {
    pub distro: String,
    pub user: String,
    pub client: String,
    pub docker_cli: String,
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Container {
    #[serde(rename = "ID")]
    pub id: String,
    pub names: String,
    pub image: String,
    pub state: String,
}

impl Container {
    pub fn is_running(&self) -> bool {
        self.state == "running"
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Image {
    pub repository: String,
    pub tag: String,
    pub digest: String,
    pub size: String,
}

impl Image {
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

pub struct Snapshot {
    pub version: String,
    pub containers: Vec<Container>,
    pub images: Vec<Image>,
}

pub enum Action {
    Start(String),
    Stop(String),
    Restart(String),
    RemoveContainer(String),
    Pull(String),
    RemoveImage(String),
    Run {
        image: String,
        name: String,
        command: String,
    },
}

impl Action {
    pub fn description(&self) -> &'static str {
        match self {
            Self::Start(_) => "Starting container",
            Self::Stop(_) => "Stopping container",
            Self::Restart(_) => "Restarting container",
            Self::RemoveContainer(_) => "Removing container",
            Self::Pull(_) => "Pulling image",
            Self::RemoveImage(_) => "Removing image",
            Self::Run { .. } => "Running container",
        }
    }

    pub fn success(&self) -> &'static str {
        match self {
            Self::Start(_) => "Container started.",
            Self::Stop(_) => "Container stopped.",
            Self::Restart(_) => "Container restarted.",
            Self::RemoveContainer(_) => "Container removed.",
            Self::Pull(_) => "Image pulled.",
            Self::RemoveImage(_) => "Image removed.",
            Self::Run { .. } => "Container created.",
        }
    }
}

pub trait EngineClient: Send + Sync {
    fn snapshot(&self) -> Result<Snapshot, String>;
    fn perform(&self, action: &Action) -> Result<(), String>;
    fn logs(&self, id: &str) -> Result<String, String>;
}
