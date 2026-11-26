//! Compose project selection and the supported desktop operations.

/// A Compose file on the engine host, with an optional explicit project name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposeProject {
    file: String,
    name: String,
}

impl ComposeProject {
    /// Parses the form inputs before they are passed as CLI arguments.
    ///
    /// # Errors
    /// Returns a message when the file path or project name is invalid.
    pub fn new(file: &str, name: &str) -> Result<Self, &'static str> {
        let file = file.trim();
        let name = name.trim();
        if !file.starts_with('/') || file.ends_with('/') || file.contains('\0') {
            return Err("Enter an absolute Linux path to a Compose file.");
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

    /// Working directory used to resolve `.env` and relative project paths.
    pub fn directory(&self) -> &str {
        let (parent, _) = self.file.rsplit_once('/').expect("validated absolute path");
        if parent.is_empty() { "/" } else { parent }
    }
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
}
