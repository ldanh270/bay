//! Docker CLI command mapping and inventory decoding.

use crate::compose::{ComposeOperation, ComposeProject};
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

/// Keeps the managed distro awake while the Windows desktop window is open.
/// Closing the child's stdin on app exit lets the Linux process exit naturally.
#[cfg(windows)]
pub fn hold_wsl_session(profile: &Connection) -> std::io::Result<std::process::Child> {
    use std::process::Stdio;
    let mut wsl = wsl_command(profile, "/");
    process::hide_console(&mut wsl);
    wsl.args(["--exec", "/bin/cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

fn wsl_command(profile: &Connection, directory: &str) -> Command {
    let mut wsl = Command::new("wsl.exe");
    if !profile.distro.is_empty() {
        wsl.args(["--distribution", &profile.distro]);
    }
    if !profile.user.is_empty() {
        wsl.args(["--user", &profile.user]);
    }
    wsl.args(["--cd", directory]);
    wsl
}

impl CliEngine {
    /// Builds an adapter without launching a command or opening a socket.
    pub fn new(connection: Connection) -> Self {
        Self(connection)
    }

    fn command(&self, directory: Option<&str>) -> Command {
        let profile = &self.0;
        if cfg!(windows) {
            let mut wsl = wsl_command(profile, directory.unwrap_or("/"));
            wsl.args(["--exec", "env"]);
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
            if let Some(directory) = directory {
                local.current_dir(directory);
            }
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
        let mut command = self.command(None);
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
        let mut snapshot = self.inventory()?;
        if let Some(error) = snapshot
            .containers_error
            .take()
            .or(snapshot.images_error.take())
        {
            return Err(error);
        }
        Ok(snapshot)
    }

    fn inventory(&self) -> Result<Snapshot, String> {
        let version = self.run(
            &["version", "--format", "{{.Server.Version}}"],
            DEFAULT_TIMEOUT,
            LOG_LIMIT,
        )?;
        let containers = self
            .list::<ContainerRow>(&[
                "container",
                "ls",
                "--all",
                "--no-trunc",
                "--format",
                "{{json .}}",
            ])
            .map(|rows| rows.into_iter().map(Container::from).collect());
        let images = self
            .list::<ImageRow>(&[
                "image",
                "ls",
                "--digests",
                "--no-trunc",
                "--format",
                "{{json .}}",
            ])
            .map(|rows| rows.into_iter().map(Image::from).collect());
        let mut snapshot = Snapshot {
            version: version.stdout.text.trim().into(),
            ..Snapshot::default()
        };
        match containers {
            Ok(rows) => snapshot.containers = rows,
            Err(error) => snapshot.containers_error = Some(error),
        }
        match images {
            Ok(rows) => snapshot.images = rows,
            Err(error) => snapshot.images_error = Some(error),
        }
        Ok(snapshot)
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
        Ok(display_output(logs))
    }

    fn compose(
        &self,
        project: &ComposeProject,
        operation: ComposeOperation,
    ) -> Result<String, String> {
        self.0.validate()?;
        let mut command = self.command(Some(project.directory()));
        command.args(["compose", "--ansi", "never", "--file", project.file()]);
        if !project.name().is_empty() {
            command.args(["--project-name", project.name()]);
        }
        let (arguments, timeout): (&[&str], _) = match operation {
            ComposeOperation::Up => (
                &["up", "--detach", "--wait", "--wait-timeout", "90"],
                PULL_TIMEOUT,
            ),
            ComposeOperation::BuildUp => (
                &[
                    "up",
                    "--build",
                    "--detach",
                    "--wait",
                    "--wait-timeout",
                    "90",
                ],
                PULL_TIMEOUT,
            ),
            ComposeOperation::Stop => (&["stop"], PULL_TIMEOUT),
            ComposeOperation::Restart => (&["restart"], PULL_TIMEOUT),
            ComposeOperation::Down => (&["down"], PULL_TIMEOUT),
            ComposeOperation::Status => (&["ps", "--all"], DEFAULT_TIMEOUT),
            ComposeOperation::Logs => (&["logs", "--no-color"], DEFAULT_TIMEOUT),
        };
        command.args(arguments);
        process::run(command, timeout, LOG_LIMIT).map(display_output)
    }
}

fn display_output(output: Output) -> String {
    let mut text = String::new();
    if output.stdout.truncated || output.stderr.truncated {
        text.push_str("[Showing the most recent output]\n");
    }
    text.push_str(&output.stdout.text);
    if !output.stderr.text.is_empty() {
        if !output.stdout.text.is_empty() {
            text.push_str("\n[stderr]\n");
        }
        text.push_str(&output.stderr.text);
    }
    text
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

    #[test]
    #[ignore = "requires a disposable Compose project and Docker Engine socket"]
    fn compose_through_desktop_adapter() {
        let connection =
            serde_json::from_str(&std::env::var("RDOCKER_DESKTOP_CONNECTION").unwrap()).unwrap();
        let file = std::env::var("RDOCKER_TEST_COMPOSE_FILE").unwrap();
        let name = format!("rdocker-desktop-test-{}", std::process::id());
        let project = ComposeProject::new(&file, &name).unwrap();
        let engine = CliEngine::new(connection);
        let result = (|| -> Result<(), String> {
            use ComposeOperation as Op;
            engine.compose(&project, Op::BuildUp)?;
            let status = engine.compose(&project, Op::Status)?;
            let logs = engine.compose(&project, Op::Logs)?;
            let running = engine.snapshot()?.containers.into_iter().any(|container| {
                container.names.starts_with(&format!("{name}-")) && container.is_running()
            });
            if !running
                || !status.contains(&name)
                || !logs.contains("rdocker-fixture")
                || !logs.contains("rdocker-built")
            {
                return Err(format!("Unexpected project output: {status}\n{logs}"));
            }
            engine.compose(&project, Op::Restart)?;
            engine.compose(&project, Op::Stop)?;
            Ok(())
        })();
        let cleanup = engine.compose(&project, ComposeOperation::Down);
        result.unwrap();
        cleanup.unwrap();
        assert!(
            !engine
                .snapshot()
                .unwrap()
                .containers
                .iter()
                .any(|container| container.names.starts_with(&format!("{name}-")))
        );
    }
}
