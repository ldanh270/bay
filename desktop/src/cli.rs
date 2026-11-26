//! Docker CLI command mapping and inventory decoding.

use crate::engine::{Action, Connection, Container, EngineClient, Image, Snapshot};
use crate::process::{self, Output};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::process::Command;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(35);
const PULL_TIMEOUT: Duration = Duration::from_secs(600);
const LIST_LIMIT: usize = 8 * 1024 * 1024;
const LOG_LIMIT: usize = 128 * 1024;

/// Engine adapter using `rdocker`, inside WSL on Windows.
pub struct CliEngine(Connection);

impl CliEngine {
    /// Builds an adapter without launching a command or opening a socket.
    pub fn new(connection: Connection) -> Self {
        Self(connection)
    }

    fn command(&self) -> Command {
        let profile = &self.0;
        if cfg!(windows) {
            let mut wsl = Command::new("wsl.exe");
            if !profile.distro.is_empty() {
                wsl.args(["--distribution", &profile.distro]);
            }
            if !profile.user.is_empty() {
                wsl.args(["--user", &profile.user]);
            }
            wsl.args(["--cd", "/", "--exec", "env"]);
            if !profile.docker_cli.is_empty() {
                wsl.arg(format!("RDOCKER_DOCKER_CLI={}", profile.docker_cli));
            }
            if !profile.socket.is_empty() {
                wsl.arg(format!("RDOCKER_HOST=unix://{}", profile.socket));
            }
            wsl.arg(&profile.client);
            wsl
        } else {
            let mut local = Command::new(&profile.client);
            if !profile.docker_cli.is_empty() {
                local.env("RDOCKER_DOCKER_CLI", &profile.docker_cli);
            }
            if !profile.socket.is_empty() {
                local.env("RDOCKER_HOST", format!("unix://{}", profile.socket));
            }
            local
        }
    }

    fn run(&self, arguments: &[&str], timeout: Duration, limit: usize) -> Result<Output, String> {
        self.0.validate()?;
        let mut command = self.command();
        command.args(arguments);
        process::run(command, timeout, limit)
    }

    fn list<T: DeserializeOwned>(&self, args: &[&str]) -> Result<Vec<T>, String> {
        let output = self.run(args, DEFAULT_TIMEOUT, LIST_LIMIT)?.stdout;
        if output.truncated {
            return Err("The engine resource list exceeds the desktop display limit.".into());
        }
        output
            .text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                serde_json::from_str(line)
                    .map_err(|error| format!("Invalid engine response: {error}"))
            })
            .collect()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ContainerRow {
    #[serde(rename = "ID")]
    id: String,
    names: String,
    image: String,
    state: String,
}

impl From<ContainerRow> for Container {
    fn from(row: ContainerRow) -> Self {
        Self {
            id: row.id,
            names: row.names,
            image: row.image,
            state: row.state,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ImageRow {
    repository: String,
    tag: String,
    digest: String,
    size: String,
}

impl From<ImageRow> for Image {
    fn from(row: ImageRow) -> Self {
        Self {
            repository: row.repository,
            tag: row.tag,
            digest: row.digest,
            size: row.size,
        }
    }
}

impl EngineClient for CliEngine {
    fn snapshot(&self) -> Result<Snapshot, String> {
        let version = self.run(
            &["version", "--format", "{{.Server.Version}}"],
            DEFAULT_TIMEOUT,
            LOG_LIMIT,
        )?;
        let containers = self.list::<ContainerRow>(&[
            "container",
            "ls",
            "--all",
            "--no-trunc",
            "--format",
            "{{json .}}",
        ])?;
        let images = self.list::<ImageRow>(&[
            "image",
            "ls",
            "--digests",
            "--no-trunc",
            "--format",
            "{{json .}}",
        ])?;
        Ok(Snapshot {
            version: version.stdout.text.trim().into(),
            containers: containers.into_iter().map(Container::from).collect(),
            images: images.into_iter().map(Image::from).collect(),
        })
    }

    fn perform(&self, action: &Action) -> Result<(), String> {
        let mut timeout = DEFAULT_TIMEOUT;
        let arguments = match action {
            Action::Start(id) => vec!["container", "start", "--", id],
            Action::Stop(id) => vec!["container", "stop", "--", id],
            Action::Restart(id) => vec!["container", "restart", "--", id],
            Action::RemoveContainer(id) => vec!["container", "rm", "--", id],
            Action::RemoveImage(name) => vec!["image", "rm", "--", name],
            Action::Pull(name) => {
                timeout = PULL_TIMEOUT;
                vec!["image", "pull", "--", name]
            }
            Action::Run {
                image,
                name,
                command,
            } => {
                let mut run = vec!["run", "--detach", "--pull=never", "--network=none"];
                if !name.is_empty() {
                    run.extend(["--name", name.as_str()]);
                }
                if !command.is_empty() {
                    run.extend(["--entrypoint", "/bin/sh"]);
                }
                run.extend(["--", image]);
                if !command.is_empty() {
                    run.extend(["-c", command]);
                }
                run
            }
        };
        self.run(&arguments, timeout, LOG_LIMIT).map(|_| ())
    }

    fn logs(&self, id: &str) -> Result<String, String> {
        let logs = self.run(&["container", "logs", "--", id], DEFAULT_TIMEOUT, LOG_LIMIT)?;
        let mut text = String::new();
        if logs.stdout.truncated || logs.stderr.truncated {
            text.push_str("[Showing the most recent output]\n");
        }
        text.push_str(&logs.stdout.text);
        if !logs.stderr.text.is_empty() {
            if !logs.stdout.text.is_empty() {
                text.push_str("\n[stderr]\n");
            }
            text.push_str(&logs.stderr.text);
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_reference_preserves_a_digest_without_a_tag() {
        let row: ImageRow = serde_json::from_str(
            r#"{"Repository":"alpine","Tag":"<none>","Digest":"sha256:test","Size":"8MB"}"#,
        )
        .unwrap();
        assert_eq!(
            Image::from(row).reference().as_deref(),
            Some("alpine@sha256:test")
        );
    }
}
