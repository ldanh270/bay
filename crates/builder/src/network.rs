use std::{
    io,
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) async fn launch(
    youki: &Path,
    state: &Path,
    bundle: &Path,
    helper: Option<&Path>,
) -> io::Result<(Child, Option<Child>)> {
    let mut command = if helper.is_some() {
        let mut command = Command::new("unshare");
        if rdocker_runtime::bundle::current_uid_gid_bounds().is_some() {
            command.args(["--net", "--", "sh", "-c"]);
        } else {
            command.args(["--user", "--map-root-user", "--net", "--", "sh", "-c"]);
        }
        command
            .arg(r#"printf ready; IFS= read -r gate && [ "$gate" = start ] || exit 1; exec "$@" </dev/null >&2"#)
            .arg("rdocker-build")
            .arg(youki)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        command
    } else {
        let mut command = Command::new(youki);
        command.stdin(Stdio::null()).stdout(Stdio::null());
        command
    };
    let mut child = command
        .arg("--root")
        .arg(state)
        .args(["run", "--bundle"])
        .arg(bundle)
        .arg("build")
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let Some(helper) = helper else {
        return Ok((child, None));
    };

    let mut ready = [0; 5];
    let mut gate = child.stdout.take().expect("unshare readiness pipe");
    wait_ready(&mut gate, &mut ready, "private build namespace").await?;
    if &ready != b"ready" {
        return Err(io::Error::other(
            "private build namespace returned an invalid handshake",
        ));
    }
    let pid = child
        .id()
        .ok_or_else(|| io::Error::other("private build namespace exited"))?;
    let network = start_slirp(helper, pid).await?;
    let mut gate = child.stdin.take().expect("unshare activation pipe");
    gate.write_all(b"start\n").await?;
    Ok((child, Some(network)))
}

async fn start_slirp(helper: &Path, pid: u32) -> io::Result<Child> {
    let (reader, writer) = UnixStream::pair()?;
    reader.set_nonblocking(true)?;
    let mut reader = tokio::net::UnixStream::from_std(reader)?;
    let fd = writer.as_raw_fd();
    let mut command = Command::new(helper);
    command
        .args([
            "--configure",
            "--disable-host-loopback",
            "--disable-dns",
            "--enable-sandbox",
            "--enable-seccomp",
            "--mtu=1500",
            "--exit-fd=0",
            "--ready-fd",
        ])
        .arg(fd.to_string())
        .arg(pid.to_string())
        .arg("rdtap0")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // Only this socket must remain open across exec. fcntl is signal-safe after fork.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn()?;
    drop(writer);
    wait_ready(&mut reader, &mut [0], "slirp4netns").await?;
    Ok(child)
}

async fn wait_ready(
    reader: &mut (impl tokio::io::AsyncRead + Unpin),
    handshake: &mut [u8],
    service: &str,
) -> io::Result<()> {
    tokio::time::timeout(STARTUP_TIMEOUT, reader.read_exact(handshake))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                format!("{service} startup timed out"),
            )
        })?
        .map_err(|error| {
            io::Error::new(error.kind(), format!("{service} startup failed: {error}"))
        })?;
    Ok(())
}
