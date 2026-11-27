//! Compose project selection and the supported desktop operations.

use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// A Compose file on the engine host, with an optional explicit project name.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ComposeProject {
    file: String,
    name: String,
    #[serde(skip)]
    confirmed_name: Option<String>,
}

impl PartialEq for ComposeProject {
    fn eq(&self, other: &Self) -> bool {
        self.file == other.file && self.name == other.name
    }
}

impl Eq for ComposeProject {}

impl ComposeProject {
    /// Parses the form inputs before they are passed as CLI arguments.
    ///
    /// # Errors
    /// Returns a message when the file path or project name is invalid.
    pub fn new(file: &str, name: &str) -> Result<Self, &'static str> {
        let file = file.trim();
        #[cfg(windows)]
        let file = windows_path(file);
        let name = name.trim();
        if !file.starts_with('/')
            || file.ends_with('/')
            || file.contains('\0')
            || (cfg!(windows) && file.starts_with("//"))
        {
            return Err(if cfg!(windows) {
                r"Enter a Linux path to the file, such as /home/me/compose.yaml, or a Windows drive path such as C:\project\compose.yaml, which maps to /mnt/c/project/compose.yaml."
            } else {
                "Enter an absolute Linux path to a Compose file."
            });
        }
        let mut characters = name.bytes();
        if characters
            .next()
            .is_some_and(|first| !matches!(first, b'a'..=b'z' | b'0'..=b'9'))
            || characters.any(|byte| !matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
        {
            return Err(
                "A project name starts with a lowercase letter or digit and can also contain hyphens and underscores.",
            );
        }
        Ok(Self {
            file: file.into(),
            name: name.into(),
            confirmed_name: None,
        })
    }

    /// Absolute file path as seen by Docker Compose.
    pub fn file(&self) -> &str {
        &self.file
    }

    /// Optional project name, empty when Compose should determine it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Project name sent to Compose. A removal uses the name shown in the preview.
    pub fn effective_name(&self) -> &str {
        self.confirmed_name.as_deref().unwrap_or(&self.name)
    }

    /// Pins the verified name for a removal while retaining the form's project identity.
    pub fn confirm_name(&self, name: &str) -> Option<Self> {
        if name.is_empty() || (!self.name.is_empty() && self.name != name) {
            return None;
        }
        let resolved = Self::new(&self.file, name).ok()?.name;
        if resolved != name {
            return None;
        }
        let mut project = self.clone();
        project.confirmed_name = Some(resolved);
        Some(project)
    }

    /// Clears a removal's pinned name so a new check resolves the file again.
    pub fn unconfirmed(mut self) -> Self {
        self.confirmed_name = None;
        self
    }

    /// Working directory used to resolve `.env` and relative project paths.
    pub fn directory(&self) -> &str {
        let (parent, _) = self.file.rsplit_once('/').expect("validated absolute path");
        if parent.is_empty() { "/" } else { parent }
    }
}

#[cfg(windows)]
fn windows_path(file: &str) -> std::borrow::Cow<'_, str> {
    let file = file
        .strip_prefix('"')
        .and_then(|path| path.strip_suffix('"'))
        .unwrap_or(file);
    let drive_path = file.strip_prefix(r"\\?\").unwrap_or(file);
    if let [drive, b':', b'\\' | b'/', ..] = drive_path.as_bytes()
        && drive.is_ascii_alphabetic()
    {
        let mut components = drive_path[3..].split(['\\', '/']);
        let mut relative = Vec::new();
        for component in components.clone() {
            match component {
                ".." => {
                    relative.pop();
                }
                "" | "." => {}
                component => relative.push(component),
            }
        }
        let drive = char::from(drive.to_ascii_lowercase());
        let mut mapped = format!("/mnt/{drive}/{}", relative.join("/"));
        if matches!(components.next_back(), Some("" | "." | "..")) {
            mapped.push('/');
        }
        return mapped.into();
    }
    file.into()
}

/// An operation offered for one selected Compose project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposeOperation {
    /// Starts services and waits for running or healthy state.
    Up,
    /// Rebuilds services with a build context, then starts the project.
    BuildUp,
    /// Stops the services without removing containers.
    Stop,
    /// Restarts existing service containers.
    Restart,
    /// Removes the project containers and networks.
    Down,
    /// Reads the current service status.
    Status,
    /// Reads a snapshot of project logs.
    Logs,
}

impl ComposeOperation {
    /// Whether a fresh inventory is needed after the operation.
    pub fn changes_resources(self) -> bool {
        !matches!(self, Self::Status | Self::Logs)
    }

    /// Describes the action in terms of its effect in the desktop UI.
    pub fn label(self) -> &'static str {
        match self {
            Self::Up => "Start services",
            Self::BuildUp => "Build and start",
            Self::Stop => "Stop services",
            Self::Restart => "Restart services",
            Self::Down => "Remove project resources",
            Self::Status => "Check project",
            Self::Logs => "View logs",
        }
    }
}

/// The project name and services resolved by Compose, with the engine's container status.
#[derive(Debug, Deserialize, Serialize)]
pub struct ComposeStatus {
    pub name: String,
    pub services: Vec<String>,
    pub containers: Vec<ComposeContainer>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub warnings: String,
}

/// One container returned by Compose when checking a project.
#[derive(Debug, Deserialize, Serialize)]
pub struct ComposeContainer {
    pub name: String,
    pub service: String,
    pub state: String,
    pub status: String,
}

/// The latest completed result for one project and action.
pub struct ComposeOutput {
    pub operation: ComposeOperation,
    pub completed_at: SystemTime,
    pub result: Result<String, String>,
}

/// The last check, logs, and lifecycle command for the selected project.
#[derive(Default)]
pub struct ComposeOutputs {
    pub status: Option<ComposeOutput>,
    pub logs: Option<ComposeOutput>,
    pub operation: Option<ComposeOutput>,
    status_data: Option<ComposeStatus>,
}

impl ComposeOutputs {
    /// Updates the result for its own category, preserving the others.
    pub fn record(&mut self, mut output: ComposeOutput) {
        match output.operation {
            ComposeOperation::Status => {
                self.status_data = output
                    .result
                    .as_ref()
                    .ok()
                    .and_then(|text| serde_json::from_str::<ComposeStatus>(text).ok());
                if self.status_data.is_none() && output.result.is_ok() {
                    output.result =
                        Err("Compose returned an invalid project status response.".into());
                }
                self.status = Some(output);
            }
            ComposeOperation::Logs => self.logs = Some(output),
            _ => self.operation = Some(output),
        }
    }

    /// Returns data from the current status result if the check succeeded.
    pub fn status_data(&self) -> Option<&ComposeStatus> {
        self.status_data.as_ref()
    }

    /// Whether the check predates a lifecycle operation that may have changed resources.
    pub fn status_is_stale(&self) -> bool {
        self.status
            .as_ref()
            .zip(self.operation.as_ref())
            .is_some_and(|(status, operation)| status.completed_at < operation.completed_at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[cfg(windows)]
    #[test]
    fn windows_drive_path_is_converted_to_the_wsl_mount() {
        let project = ComposeProject::new(r#""D:\Work Folder\compose.yaml""#, "web").unwrap();
        assert_eq!(project.file(), "/mnt/d/Work Folder/compose.yaml");
        assert_eq!(project.directory(), "/mnt/d/Work Folder");
    }

    #[cfg(windows)]
    #[test]
    fn mapped_paths_cannot_walk_above_their_drive_root() {
        let project = ComposeProject::new(r"C:\..\..\Temp\compose.yaml", "").unwrap();
        assert_eq!(project.file(), "/mnt/c/Temp/compose.yaml");
    }

    #[test]
    fn invalid_windows_paths_cannot_target_a_project() {
        assert!(ComposeProject::new(r"C:compose.yaml", "").is_err());
        assert!(ComposeProject::new(r"\\server\share\compose.yaml", "").is_err());
    }

    #[test]
    fn removal_uses_the_name_verified_by_compose() {
        let project = ComposeProject::new("/work/compose.yaml", "").unwrap();
        let confirmed = project.confirm_name("resolved-name").unwrap();
        assert_eq!(confirmed.effective_name(), "resolved-name");
        assert_eq!(confirmed, project);
        assert_eq!(confirmed.unconfirmed().effective_name(), "");

        let explicit = ComposeProject::new(project.file(), "explicit").unwrap();
        assert!(explicit.confirm_name("different-project").is_none());
        assert!(project.confirm_name("").is_none());
        assert!(project.confirm_name(" resolved-name ").is_none());
    }

    #[test]
    fn project_check_survives_logs_and_flags_when_lifecycle_changes_it() {
        let time = SystemTime::UNIX_EPOCH;
        let mut outputs = ComposeOutputs::default();
        outputs.record(ComposeOutput {
            operation: ComposeOperation::Status,
            completed_at: time,
            result: Ok(r#"{"name":"project","services":["web"],"containers":[]}"#.into()),
        });
        outputs.record(ComposeOutput {
            operation: ComposeOperation::Logs,
            completed_at: time + Duration::from_secs(1),
            result: Ok("web | example log".into()),
        });
        assert!(!outputs.status_is_stale());
        outputs.record(ComposeOutput {
            operation: ComposeOperation::Up,
            completed_at: time + Duration::from_secs(2),
            result: Ok("started web".into()),
        });
        assert_eq!(outputs.status_data().unwrap().name, "project");
        assert!(outputs.status_is_stale());
        assert_eq!(
            outputs.logs.unwrap().result.as_deref(),
            Ok("web | example log")
        );
    }
}
