use crate::engine::{Action, Connection, EngineClient, Snapshot};
use serde::de::DeserializeOwned;
use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(35);
const PULL_TIMEOUT: Duration = Duration::from_secs(600);
const LIST_LIMIT: usize = 8 * 1024 * 1024;
const LOG_LIMIT: usize = 128 * 1024;

pub struct CliEngine(Connection);

impl CliEngine {
    pub fn new(connection: Connection) -> Self {
        Self(connection)
    }

    fn command(&self) -> Command {
        let profile = &self.0;
        let mut command = if cfg!(windows) {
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
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, arguments: &[&str], timeout: Duration, limit: usize) -> Result<Output, String> {
        self.0.validate()?;
        let mut child = self
            .command()
            .args(arguments)
            .spawn()
            .map_err(|error| format!("Could not launch rdocker: {error}"))?;
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let out = thread::spawn(move || read_tail(stdout, limit));
        let err = thread::spawn(move || read_tail(stderr, limit));
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                break status;
            }
            if start.elapsed() >= timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "rdocker did not respond within {} seconds.",
                    timeout.as_secs()
                ));
            }
            thread::sleep(Duration::from_millis(35));
        };
        let stdout = join_reader(out)?;
        let stderr = join_reader(err)?;
        if !status.success() {
            let detail = if stderr.text.trim().is_empty() {
                &stdout.text
            } else {
                &stderr.text
            };
            let detail: String = detail.trim().chars().take(1200).collect();
            return Err(if detail.is_empty() {
                format!("rdocker exited with {status}.")
            } else {
                detail
            });
        }
        Ok(Output { stdout, stderr })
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

impl EngineClient for CliEngine {
    fn snapshot(&self) -> Result<Snapshot, String> {
        let version = self.run(
            &["version", "--format", "{{.Server.Version}}"],
            DEFAULT_TIMEOUT,
            LOG_LIMIT,
        )?;
        let containers = self.list(&[
            "container",
            "ls",
            "--all",
            "--no-trunc",
            "--format",
            "{{json .}}",
        ])?;
        let images = self.list(&[
            "image",
            "ls",
            "--digests",
            "--no-trunc",
            "--format",
            "{{json .}}",
        ])?;
        Ok(Snapshot {
            version: version.stdout.text.trim().into(),
            containers,
            images,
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

struct Captured {
    text: String,
    truncated: bool,
}

struct Output {
    stdout: Captured,
    stderr: Captured,
}

fn join_reader(reader: thread::JoinHandle<io::Result<Captured>>) -> Result<Captured, String> {
    reader
        .join()
        .map_err(|_| "Could not read rdocker output.".to_owned())?
        .map_err(|error| error.to_string())
}

fn read_tail(mut source: impl Read, limit: usize) -> io::Result<Captured> {
    let mut buffer = [0; 8192];
    let mut tail = std::collections::VecDeque::new();
    let mut truncated = false;
    loop {
        let size = source.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        tail.extend(buffer[..size].iter().copied());
        let excess = tail.len().saturating_sub(limit);
        if excess != 0 {
            truncated = true;
            tail.drain(..excess);
        }
    }
    let bytes = tail.make_contiguous();
    let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0) {
        let bytes = bytes.strip_prefix(&[0xff, 0xfe]).unwrap_or(bytes);
        let chars: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        String::from_utf16_lossy(&chars)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    Ok(Captured { text, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_capture_keeps_only_the_tail() {
        let capture = read_tail("123456789".as_bytes(), 4).unwrap();
        assert!(capture.truncated);
        assert_eq!(capture.text, "6789");
    }

    #[test]
    fn image_reference_preserves_a_digest_without_a_tag() {
        let image: crate::engine::Image = serde_json::from_str(
            r#"{"Repository":"alpine","Tag":"<none>","Digest":"sha256:test","Size":"8MB"}"#,
        )
        .unwrap();
        assert_eq!(image.reference().as_deref(), Some("alpine@sha256:test"));
    }
}
