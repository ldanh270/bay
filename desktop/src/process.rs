//! Subprocess execution and bounded output capture for the desktop adapter.

use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Runs a non-interactive command while draining both output streams.
///
/// Each stream retains at most `limit` bytes. The same deadline applies to the
/// child and its output pipes, including a pipe inherited by a descendant.
///
/// # Errors
///
/// Returns a displayable message when spawning, waiting, capturing output, or
/// the command itself fails.
pub(super) fn run(mut command: Command, timeout: Duration, limit: usize) -> Result<Output, String> {
    #[cfg(windows)]
    hide_console(&mut command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("Could not launch rdocker: {error}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let deadline = Instant::now() + timeout;
    let out = capture(stdout, limit);
    let err = capture(stderr, limit);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(35)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match result {
                    Err(error) => format!("Could not wait for rdocker: {error}"),
                    Ok(_) => format!(
                        "rdocker did not respond within {} seconds.",
                        timeout.as_secs()
                    ),
                });
            }
        }
    };
    let stdout = receive(out, deadline)?;
    let stderr = receive(err, deadline)?;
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

/// Launches a CLI process without opening a Windows console window.
#[cfg(windows)]
pub(super) fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// The retained text and whether earlier bytes were discarded.
pub(super) struct Captured {
    /// UTF-8 text with replacement characters for undecodable bytes.
    pub(super) text: String,
    /// True when the original byte count exceeded the capture limit.
    pub(super) truncated: bool,
}

/// The two output streams captured from a successful CLI command.
pub(super) struct Output {
    /// Standard output, including command results and container stdout.
    pub(super) stdout: Captured,
    /// Standard error, including diagnostics and container stderr.
    pub(super) stderr: Captured,
}

fn capture(
    source: impl Read + Send + 'static,
    limit: usize,
) -> mpsc::Receiver<io::Result<Captured>> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(read_tail(source, limit));
    });
    receive
}

fn receive(
    reader: mpsc::Receiver<io::Result<Captured>>,
    deadline: Instant,
) -> Result<Captured, String> {
    match reader.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(mpsc::RecvTimeoutError::Timeout) => Err("Timed out waiting for rdocker output.".into()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("Could not read rdocker output.".into()),
    }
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
    fn an_open_output_pipe_cannot_extend_the_deadline() {
        let (sender, reader) = mpsc::channel();
        let result = receive(reader, Instant::now());
        assert!(matches!(result, Err(message) if message.contains("Timed out")));
        drop(sender);
    }
}
