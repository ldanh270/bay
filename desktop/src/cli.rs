//! Docker CLI command mapping and inventory decoding.

use crate::compose::{ComposeContainer, ComposeOperation, ComposeProject, ComposeStatus};
use crate::engine::{Action, Connection, Container, EngineClient, Image, Snapshot};
use crate::process::{self, Output, Progress};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::process::Command;
use std::time::Duration;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(35);
const PULL_TIMEOUT: Duration = Duration::from_secs(600);
const EXIT_DETAIL_TIMEOUT: Duration = Duration::from_secs(5);
const EXIT_DETAIL_ROWS: usize = 96;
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
        self.run_with_progress(arguments, timeout, limit, None)
    }

    fn run_with_progress(
        &self,
        arguments: &[&str],
        timeout: Duration,
        limit: usize,
        progress: Option<&Progress>,
    ) -> Result<Output, String> {
        self.0.validate()?;
        let mut command = self.command(None);
        command.args(arguments);
        process::run_with_progress(command, timeout, limit, progress.cloned())
    }

    fn list<T: DeserializeOwned>(&self, args: &[&str]) -> Result<Vec<T>, String> {
        self.list_with_timeout(args, DEFAULT_TIMEOUT)
    }

    fn list_with_timeout<T: DeserializeOwned>(
        &self,
        args: &[&str],
        timeout: Duration,
    ) -> Result<Vec<T>, String> {
        let output = self.run(args, timeout, LIST_LIMIT)?.stdout;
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

    fn enrich_exit_details(&self, containers: &mut [Container]) {
        let mut arguments = vec![
            "container",
            "inspect",
            "--format",
            r#"{"id":{{json .Id}},"state":{{json .State}}}"#,
            "--",
        ];
        let stopped = containers.iter().filter(|item| {
            matches!(item.state.as_str(), "exited" | "dead") && item.exit_code() != Some(0)
        });
        let first_id = arguments.len();
        arguments.extend(stopped.take(EXIT_DETAIL_ROWS).map(|item| item.id.as_str()));
        if arguments.len() == first_id {
            return;
        }
        // Inspection can race a removal or fail on an older engine. Keep the listed state.
        let Ok(rows) =
            self.list_with_timeout::<ContainerInspection>(&arguments, EXIT_DETAIL_TIMEOUT)
        else {
            return;
        };
        let mut details: BTreeMap<_, _> = rows.into_iter().map(|row| (row.id, row.state)).collect();
        for item in containers {
            if let Some(state) = details.remove(&item.id) {
                state.apply_to(item);
            }
        }
    }

    fn perform_action(&self, action: &Action, progress: Option<&Progress>) -> Result<(), String> {
        let mut timeout = DEFAULT_TIMEOUT;
        let arguments = match action {
            Action::Start(id) => vec!["container", "start", "--", id],
            Action::Stop(id) => vec!["container", "stop", "--", id],
            Action::Restart(id) => vec!["container", "restart", "--", id],
            Action::RemoveContainer(id) => vec!["container", "rm", "--", id],
            Action::RemoveImage(name) => vec!["image", "rm", "--no-prune", "--", name],
            Action::RemoveUntaggedImage(id) => {
                self.check_dangling_image(id)?;
                vec!["image", "rm", "--no-prune", "--", id]
            }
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
        self.run_with_progress(&arguments, timeout, LOG_LIMIT, progress)
            .map(|_| ())
    }

    fn check_dangling_image(&self, id: &str) -> Result<(), String> {
        let output = self.run(
            &[
                "image",
                "inspect",
                "--format",
                r#"{"id":{{json .Id}},"tags":{{json .RepoTags}},"digests":{{json .RepoDigests}}}"#,
                "--",
                id,
            ],
            DEFAULT_TIMEOUT,
            LIST_LIMIT,
        )?;
        if output.stdout.truncated {
            return Err("The image references exceed the desktop limit.".into());
        }
        let current: ImageReferences = serde_json::from_str(&output.stdout.text)
            .map_err(|error| format!("Invalid image inspection output: {error}"))?;
        if current.matches_untagged(id) {
            Ok(())
        } else {
            Err("This image is no longer listed as dangling. Refresh Images to check its current references.".into())
        }
    }

    fn compose_command(&self, project: &ComposeProject) -> Command {
        let mut command = self.command(Some(project.directory()));
        command.args(["compose", "--ansi", "never", "--file", project.file()]);
        if !project.effective_name().is_empty() {
            command.args(["--project-name", project.effective_name()]);
        }
        command
    }

    fn compose_status(&self, project: &ComposeProject) -> Result<String, String> {
        let mut config = self.compose_command(project);
        config.args(["config", "--format", "json"]);
        let config = process::run(config, DEFAULT_TIMEOUT, LIST_LIMIT)?;
        if config.stdout.truncated {
            return Err("The resolved Compose configuration exceeds the desktop limit.".into());
        }
        // Extract only the resolved name and service names. The config may include secrets.
        let project_config: ComposeConfig = serde_json::from_str(&config.stdout.text)
            .map_err(|error| format!("Invalid Compose configuration output: {error}"))?;

        let resolved = project
            .confirm_name(&project_config.name)
            .filter(|resolved| resolved.effective_name() == project_config.name)
            .ok_or("Compose returned an invalid or unexpected project name.")?;
        let mut status = self.compose_command(&resolved);
        status.args([
            "ps",
            "--all",
            "--orphans=false",
            "--no-trunc",
            "--format",
            "json",
        ]);
        let status = process::run(status, DEFAULT_TIMEOUT, LIST_LIMIT)?;
        if status.stdout.truncated {
            return Err("The Compose project status exceeds the desktop display limit.".into());
        }
        let containers = compose_rows(&status.stdout.text)?;
        let warnings = [config.stderr.text.trim(), status.stderr.text.trim()]
            .into_iter()
            .filter(|warning| !warning.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        serde_json::to_string(&ComposeStatus {
            name: project_config.name,
            services: project_config.services.into_keys().collect(),
            containers,
            warnings,
        })
        .map_err(|error| format!("Could not display Compose status: {error}"))
    }

    fn compose_operation(
        &self,
        project: &ComposeProject,
        operation: ComposeOperation,
        progress: Option<&Progress>,
    ) -> Result<String, String> {
        self.0.validate()?;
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
            ComposeOperation::Status => return self.compose_status(project),
            ComposeOperation::Logs => (&["logs", "--no-color"], DEFAULT_TIMEOUT),
        };
        let mut command = self.compose_command(project);
        if matches!(operation, ComposeOperation::Up | ComposeOperation::BuildUp) {
            command.args(["--progress", "plain"]);
        }
        command.args(arguments);
        process::run_with_progress(command, timeout, LOG_LIMIT, progress.cloned())
            .map(display_output)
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
    #[serde(default)]
    status: String,
    #[serde(default)]
    ports: String,
}

impl From<ContainerRow> for Container {
    fn from(row: ContainerRow) -> Self {
        Self {
            id: row.id,
            names: row.names,
            image: row.image,
            state: row.state,
            status: row.status,
            ports: row.ports,
            ..Self::default()
        }
    }
}

#[derive(Deserialize)]
struct ContainerInspection {
    id: String,
    state: ExitState,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ExitState {
    status: String,
    exit_code: Option<i32>,
    #[serde(default)]
    error: String,
    #[serde(rename = "OOMKilled", default)]
    oom_killed: bool,
}

impl ExitState {
    fn apply_to(self, item: &mut Container) {
        if self.status == item.state {
            item.inspected_exit_code = self.exit_code;
            item.stop_reason = if self.oom_killed && self.error.is_empty() {
                "Killed after running out of memory.".into()
            } else {
                self.error
            };
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ServerVersion {
    version: String,
    platform: Option<EnginePlatform>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct EnginePlatform {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ImageRow {
    #[serde(rename = "ID", default)]
    id: String,
    repository: String,
    tag: String,
    digest: String,
    size: String,
}

impl From<ImageRow> for Image {
    fn from(row: ImageRow) -> Self {
        Self {
            id: row.id,
            repository: row.repository,
            tag: row.tag,
            digest: row.digest,
            size: row.size,
        }
    }
}

#[derive(Deserialize)]
struct ImageReferences {
    id: String,
    tags: serde_json::Value,
    digests: serde_json::Value,
}

impl ImageReferences {
    fn matches_untagged(&self, requested: &str) -> bool {
        let id = self.id.strip_prefix("sha256:").unwrap_or(&self.id);
        let requested = requested.strip_prefix("sha256:").unwrap_or(requested);
        id.len() == 64
            && id.bytes().all(|byte| byte.is_ascii_hexdigit())
            && id == requested
            && [&self.tags, &self.digests]
                .into_iter()
                .all(|aliases| aliases.is_null() || aliases.as_array().is_some_and(Vec::is_empty))
    }
}

#[derive(Deserialize)]
struct ComposeConfig {
    name: String,
    services: BTreeMap<String, serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ComposeRow {
    name: String,
    service: String,
    state: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    health: String,
    exit_code: Option<i32>,
}

fn compose_rows(output: &str) -> Result<Vec<ComposeContainer>, String> {
    let output = output.trim();
    let invalid = |error| format!("Invalid Compose status output: {error}");
    let rows: Vec<ComposeRow> = if output.starts_with('[') {
        serde_json::from_str(output).map_err(invalid)?
    } else {
        serde_json::Deserializer::from_str(output)
            .into_iter()
            .collect::<Result<_, _>>()
            .map_err(invalid)?
    };
    Ok(rows
        .into_iter()
        .map(|row| {
            let status = if !row.status.is_empty() {
                row.status
            } else if !row.health.is_empty() {
                row.health
            } else if let Some(code) = row.exit_code.filter(|_| row.state == "exited") {
                format!("Exit code {code}")
            } else {
                String::new()
            };
            ComposeContainer {
                name: row.name,
                service: row.service,
                state: row.state,
                status,
            }
        })
        .collect())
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
            &["version", "--format", "{{json .Server}}"],
            DEFAULT_TIMEOUT,
            LOG_LIMIT,
        )?;
        let version: ServerVersion = serde_json::from_str(&version.stdout.text)
            .map_err(|error| format!("Invalid engine version response: {error}"))?;
        let containers = self
            .list::<ContainerRow>(&[
                "container",
                "ls",
                "--all",
                "--no-trunc",
                "--format",
                "{{json .}}",
            ])
            .map(|rows| rows.into_iter().map(Container::from).collect::<Vec<_>>());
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
            version: version.version,
            engine_name: version
                .platform
                .map_or_else(String::new, |platform| platform.name),
            ..Snapshot::default()
        };
        match containers {
            Ok(mut rows) => {
                self.enrich_exit_details(&mut rows);
                snapshot.containers = rows;
            }
            Err(error) => snapshot.containers_error = Some(error),
        }
        match images {
            Ok(rows) => snapshot.images = rows,
            Err(error) => snapshot.images_error = Some(error),
        }
        Ok(snapshot)
    }

    fn perform(&self, action: &Action) -> Result<(), String> {
        self.perform_action(action, None)
    }

    fn perform_with_progress(&self, action: &Action, progress: &Progress) -> Result<(), String> {
        self.perform_action(action, Some(progress))
    }

    fn logs(&self, id: &str) -> Result<String, String> {
        container_logs(id, |args| self.run(args, DEFAULT_TIMEOUT, LOG_LIMIT)).map(display_output)
    }

    fn compose(
        &self,
        project: &ComposeProject,
        operation: ComposeOperation,
    ) -> Result<String, String> {
        self.compose_operation(project, operation, None)
    }

    fn compose_with_progress(
        &self,
        project: &ComposeProject,
        operation: ComposeOperation,
        progress: &Progress,
    ) -> Result<String, String> {
        self.compose_operation(project, operation, Some(progress))
    }
}

fn container_logs(
    id: &str,
    mut read: impl FnMut(&[&str]) -> Result<Output, String>,
) -> Result<Output, String> {
    match read(&[
        "container",
        "logs",
        "--timestamps",
        "--tail",
        "1000",
        "--",
        id,
    ]) {
        Err(error)
            if error.contains("timestamps, and log range selection are not supported yet") =>
        {
            read(&["container", "logs", "--", id])
        }
        result => result,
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
    fn server_version_preserves_the_engine_platform() {
        let version: ServerVersion =
            serde_json::from_str(r#"{"Platform":{"Name":"rdocker"},"Version":"0.1.0"}"#).unwrap();
        assert_eq!(version.version, "0.1.0");
        assert_eq!(version.platform.unwrap().name, "rdocker");
    }

    #[test]
    fn container_status_keeps_health_ports_and_exit_code() {
        let running: ContainerRow = serde_json::from_str(
            r#"{"ID":"f00d","Names":"svc","Image":"web","State":"running","Status":"Up 5 minutes (unhealthy)","Ports":"0.0.0.0:8080->80/tcp"}"#,
        ).unwrap();
        let running = Container::from(running);
        assert_eq!(running.health(), Some("Unhealthy"));
        assert!(running.status.contains("5 minutes"));
        assert_eq!(running.ports, "0.0.0.0:8080->80/tcp");
        assert_eq!(running.exit_code(), None);

        let exited: ContainerRow = serde_json::from_str(
            r#"{"ID":"abcd","Names":"worker","Image":"jobs","State":"exited","Status":"Exited (42) 2 minutes ago"}"#,
        ).unwrap();
        let exited = Container::from(exited);
        assert_eq!(exited.exit_code(), Some(42));
        assert!(exited.ports.is_empty());
    }

    #[test]
    fn exit_inspection_keeps_runtime_reason_only_for_the_listed_state() {
        let row: ContainerInspection = serde_json::from_str(
            r#"{"id":"abcd","state":{"Status":"exited","ExitCode":137,"OOMKilled":true}}"#,
        )
        .unwrap();
        let mut item = Container {
            id: row.id,
            state: "exited".into(),
            ..Container::default()
        };
        row.state.apply_to(&mut item);
        assert_eq!(item.exit_code(), Some(137));
        assert_eq!(item.stop_reason, "Killed after running out of memory.");

        let state: ExitState =
            serde_json::from_str(r#"{"Status":"running","ExitCode":0}"#).unwrap();
        state.apply_to(&mut item);
        assert_eq!(item.exit_code(), Some(137));
    }

    #[test]
    fn dangling_removal_requires_a_full_matching_id_without_aliases() {
        let id = format!("sha256:{}", "a".repeat(64));
        let row: ImageRow = serde_json::from_str(&format!(
            r#"{{"ID":"{id}","Repository":"<none>","Tag":"<none>","Digest":"<none>","Size":"8MB"}}"#,
        )).unwrap();
        let image = Image::from(row);
        assert!(image.reference().is_none());
        assert_eq!(image.local_reference().as_deref(), Some(id.as_str()));
        for (tags, digests, expected) in [
            ("[]", "null", true),
            (r#"["alpine:latest"]"#, "[]", false),
            ("null", r#"["alpine@sha256:abc"]"#, false),
        ] {
            let current: ImageReferences = serde_json::from_str(&format!(
                r#"{{"id":"{id}","tags":{tags},"digests":{digests}}}"#,
            ))
            .unwrap();
            assert_eq!(current.matches_untagged(&id), expected);
            assert!(!current.matches_untagged("aaaaaaaaaaaa"));
        }
        assert!(serde_json::from_str::<ImageReferences>(&format!(r#"{{"id":"{id}"}}"#)).is_err());
    }

    #[test]
    fn logs_retry_only_when_the_engine_does_not_support_snapshot_options() {
        let mut attempts = 0;
        let result = container_logs("f00d", |args| {
            attempts += 1;
            if attempts == 1 {
                assert_eq!(
                    args,
                    [
                        "container",
                        "logs",
                        "--timestamps",
                        "--tail",
                        "1000",
                        "--",
                        "f00d"
                    ]
                );
                Err("Error response from daemon: stdin, timestamps, and log range selection are not supported yet".into())
            } else {
                assert_eq!(args, ["container", "logs", "--", "f00d"]);
                Err("test fallback result".into())
            }
        });
        assert!(matches!(result, Err(error) if error == "test fallback result"));
        assert_eq!(attempts, 2);
        let mut attempts = 0;
        let result = container_logs("f00d", |_| {
            attempts += 1;
            Err("No such container: f00d".into())
        });
        assert!(matches!(result, Err(error) if error == "No such container: f00d"));
        assert_eq!(attempts, 1);
    }

    #[test]
    fn compose_status_parses_arrays_and_json_lines() {
        let first = r#"{"Name":"example-web-1","Service":"web","State":"running","Health":"healthy","ExitCode":0}"#;
        let second = r#"{"Name":"example-db-1","Service":"db","State":"exited","ExitCode":42}"#;
        for input in [
            format!("[{first},{second}]"),
            format!("{first}\n{second}\n"),
        ] {
            let rows = compose_rows(&input).unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].name, "example-web-1");
            assert_eq!(rows[0].status, "healthy");
            assert_eq!(rows[1].service, "db");
            assert_eq!(rows[1].status, "Exit code 42");
        }
        for input in ["[]", ""] {
            assert!(compose_rows(input).unwrap().is_empty());
        }
    }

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
