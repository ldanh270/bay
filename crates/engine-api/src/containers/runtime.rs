use rdocker_images::{BlobStore, rootfs::apply_layer};
use rdocker_runtime::{
    Process,
    bundle::{
        BindMount, NetworkHook, SecurityOptions, UserNamespace, current_uid_gid_bounds,
        write_rootless_configured,
    },
};
use rdocker_state::{EndpointRecord, ImageRecord, Store};
use serde::Deserialize;
use std::collections::HashMap;
use std::os::{
    fd::AsRawFd,
    unix::{
        fs::MetadataExt,
        process::{CommandExt, ExitStatusExt},
    },
};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use super::networks;

const BUFFER_SIZE: usize = 16 * 1024;
type LifecycleLocks = Mutex<HashMap<String, Weak<AsyncMutex<()>>>>;

#[derive(Clone)]
pub struct Runtime {
    root: PathBuf,
    daemon: PathBuf,
    youki: PathBuf,
    lifecycle_locks: Arc<LifecycleLocks>,
}

impl Runtime {
    pub fn open(root: &Path, daemon: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(root.join("containers"))?;
        fs::create_dir_all(root.join("oci"))?;
        fs::create_dir_all(root.join("networks"))?;
        Ok(Self {
            root: root.to_owned(),
            daemon,
            youki: env::var_os("RDOCKER_YOUKI").map_or_else(|| "youki".into(), PathBuf::from),
            lifecycle_locks: Arc::default(),
        })
    }

    pub(super) async fn lock_lifecycle(&self, id: &str) -> OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.lifecycle_locks.lock().expect("lifecycle lock map");
            locks.retain(|_, lock| lock.strong_count() != 0);
            if let Some(lock) = locks.get(id).and_then(Weak::upgrade) {
                lock
            } else {
                let lock = Arc::new(AsyncMutex::new(()));
                locks.insert(id.to_owned(), Arc::downgrade(&lock));
                lock
            }
        };
        lock.lock_owned().await
    }

    pub(super) fn bundle(&self, id: &str) -> PathBuf {
        self.root.join("containers").join(id)
    }

    pub(crate) fn volume_root(&self) -> PathBuf {
        self.root.join("volumes")
    }

    pub(crate) fn build_root(&self) -> PathBuf {
        self.root.join("builder")
    }

    pub(crate) fn youki_path(&self) -> &Path {
        &self.youki
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        &self,
        id: &str,
        blobs: &BlobStore,
        image: &ImageRecord,
        process: &Process,
        read_only: bool,
        mounts: &[BindMount],
        endpoint: Option<&EndpointRecord>,
        security: &SecurityOptions,
    ) -> io::Result<()> {
        #[derive(Deserialize)]
        struct Manifest {
            layers: Vec<Layer>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Layer {
            media_type: String,
            digest: String,
        }
        let manifest: Manifest =
            serde_json::from_str(&image.manifest_json).map_err(io::Error::other)?;
        let bundle = self.bundle(id);
        fs::create_dir(&bundle)?;
        let rootfs = bundle.join("rootfs");
        fs::create_dir(&rootfs)?;
        for layer in manifest.layers {
            apply_layer(&rootfs, &blobs.path(&layer.digest)?, &layer.media_type)?;
        }
        fs::File::create_new(bundle.join("stream"))?;
        let inherited = current_uid_gid_bounds()
            .map(|(max_uid, max_gid)| UserNamespace::Inherited { max_uid, max_gid });
        if let Some(endpoint) = endpoint {
            if mounts
                .iter()
                .any(|mount| matches!(mount.destination(), "/etc" | "/etc/resolv.conf"))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "bind mount overlaps the bridge's /etc/resolv.conf",
                ));
            }
            let resolv = bundle.join("resolv.conf");
            fs::write(&resolv, format!("nameserver {}\n", networks::GATEWAY))?;
            let mut with_dns = Vec::new();
            for mount in mounts {
                with_dns.push(BindMount::new(
                    mount.source(),
                    mount.destination(),
                    mount.read_only(),
                )?);
            }
            with_dns.push(BindMount::new(
                resolv
                    .to_str()
                    .ok_or_else(|| io::Error::other("invalid resolver path"))?,
                "/etc/resolv.conf",
                true,
            )?);
            return write_rootless_configured(
                &bundle,
                process,
                inherited.unwrap_or(UserNamespace::Single { uid: 0, gid: 0 }),
                read_only,
                &with_dns,
                Some(NetworkHook {
                    daemon: &self.daemon,
                    interface: &id[..12],
                    address: endpoint.address,
                }),
                security,
            );
        }
        // These syscalls take no arguments and read the caller's effective IDs.
        let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
        write_rootless_configured(
            &bundle,
            process,
            inherited.unwrap_or(UserNamespace::Single { uid, gid }),
            read_only,
            mounts,
            None,
            security,
        )
    }

    pub(super) fn start_monitor(&self, id: &str) -> io::Result<tokio::process::Child> {
        match fs::remove_file(self.bundle(id).join("pid")) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut command = std::process::Command::new(&self.daemon);
        command
            .args(["--monitor", id, "--data-root"])
            .arg(&self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .process_group(0);
        Command::from(command).spawn()
    }

    pub(super) fn ready(&self, id: &str) -> bool {
        self.bundle(id).join("pid").is_file()
    }

    pub(super) fn clear(&self, id: &str) -> io::Result<()> {
        match fs::remove_dir_all(self.bundle(id)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }

    pub(super) async fn remove(&self, id: &str) -> io::Result<()> {
        self.delete_oci(id).await?;
        let runtime = self.clone();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || runtime.clear(&id)).await?
    }

    async fn delete_oci(&self, id: &str) -> io::Result<()> {
        // Youki normally removes its own state. A failed run can leave it behind.
        match tokio::fs::symlink_metadata(self.root.join("oci").join(id)).await {
            Ok(_) => {
                let mut command = self.command();
                command.args(["delete", "--force", id]).kill_on_drop(true);
                let output =
                    tokio::time::timeout(Duration::from_secs(5), command.output()).await??;
                if !output.status.success() {
                    let diagnostics = String::from_utf8_lossy(&output.stderr);
                    return Err(io::Error::other(format!(
                        "OCI runtime could not delete the container: {}",
                        diagnostics.trim()
                    )));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }

        Ok(())
    }

    pub(super) fn command(&self) -> Command {
        let mut command = Command::new(&self.youki);
        command.arg("--root").arg(self.root.join("oci"));
        command
    }

    pub(super) async fn exec_command(&self, store: &Store, id: &str) -> io::Result<Command> {
        if let Some(endpoint) = store.network_endpoint(id).map_err(io::Error::other)? {
            let command = networks::join_runtime(&self.root, &endpoint).await?;
            Ok(self.namespace_command(command))
        } else {
            let pid = tokio::fs::read_to_string(self.bundle(id).join("pid")).await?;
            let pid = pid
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|pid| *pid != 0)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid OCI container PID")
                })?;
            let namespace = fs::File::open(format!("/proc/{pid}/ns/user"))?;
            let target = namespace.metadata()?;
            let current = fs::metadata("/proc/self/ns/user")?;
            let mut command = self.command();
            if (target.dev(), target.ino()) != (current.dev(), current.ino()) {
                // Youki needs capabilities in the container's user namespace before
                // it joins the PID namespace. The opened fd pins the namespace.
                unsafe {
                    command.pre_exec(move || {
                        if libc::setns(namespace.as_raw_fd(), libc::CLONE_NEWUSER) == -1 {
                            return Err(io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
            }
            Ok(command)
        }
    }

    fn namespace_command(&self, mut command: Command) -> Command {
        command
            .arg(&self.youki)
            .arg("--root")
            .arg(self.root.join("oci"));
        command
    }

    pub(super) async fn signal(&self, id: &str, signal: &str) -> io::Result<()> {
        let mut command = self.command();
        command.args(["kill", id, signal]).kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(5), command.output()).await??;
        if output.status.success() {
            return Ok(());
        }
        Err(io::Error::other(
            "OCI runtime could not signal the container",
        ))
    }
}

pub async fn monitor(
    runtime: &Runtime,
    store: &Store,
    id: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let record = store
        .container(id, false)?
        .filter(|record| record.id == id && record.status == "starting")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "container is not starting"))?;
    let config: serde_json::Value = serde_json::from_str(&record.config)?;
    let auto_remove = config["HostConfig"]["AutoRemove"].as_bool() == Some(true);
    let restart_policy = super::RestartPolicy::parse(&config["HostConfig"]["RestartPolicy"])
        .map_err(io::Error::other)?;
    let mut backoff_ms: u64 = 100;
    loop {
        let started_at = std::time::Instant::now();
        let (code, started, mut error) = match run(runtime, store, id, &config).await {
            Ok((code, started, diagnostics)) => (code, started, diagnostics),
            Err(error) => (125, false, Some(error.to_string())),
        };
        if !auto_remove && started && restart_policy.enabled() {
            let current = store.container(id, true)?;
            if let Some(current) = current
                && !current.manually_stopped
                && restart_policy.should_restart(code, current.restart_count)
            {
                if started_at.elapsed() >= Duration::from_secs(10) {
                    backoff_ms = 100;
                }
                store.mark_restarting(id, code, error.as_deref())?;
                let deadline = std::time::Instant::now() + Duration::from_millis(backoff_ms);
                let mut stopped = false;
                while std::time::Instant::now() < deadline {
                    if store
                        .container(id, true)?
                        .is_none_or(|record| record.manually_stopped)
                    {
                        stopped = true;
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                if !stopped && store.resume_restart(id)? {
                    backoff_ms = (backoff_ms * 2).min(10_000);
                    match fs::remove_file(runtime.bundle(id).join("pid")) {
                        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err.into()),
                        _ => {}
                    }
                    continue;
                }
            }
        }
        let removed = if auto_remove {
            match runtime.remove(id).await {
                Ok(()) => true,
                Err(failure) => {
                    let message = format!("unable to remove container: {failure}");
                    error = Some(match error {
                        Some(error) => format!("{error}\n{message}"),
                        None => message,
                    });
                    false
                }
            }
        } else {
            false
        };
        store.finish_container(id, code, started, error.as_deref(), removed)?;
        break;
    }
    Ok(())
}

async fn run(
    runtime: &Runtime,
    store: &Store,
    id: &str,
    config: &serde_json::Value,
) -> io::Result<(i64, bool, Option<String>)> {
    runtime.delete_oci(id).await?;
    let bundle = runtime.bundle(id);
    let health = super::health::parse(&config["Healthcheck"]).map_err(io::Error::other)?;
    super::health::reset(&bundle, health.is_some())?;
    let mut output = tokio::fs::OpenOptions::new()
        .append(true)
        .open(bundle.join("stream"))
        .await?;
    let endpoint = store.network_endpoint(id).map_err(io::Error::other)?;
    let (mut command, mut relays) = if let Some(endpoint) = endpoint {
        let command =
            networks::connect_runtime(&runtime.root, &runtime.daemon, store, &endpoint).await?;
        let command = runtime.namespace_command(command);
        let ports = networks::ports(config).map_err(|(_, message)| io::Error::other(message))?;
        let relays = networks::publish(&runtime.root, &endpoint, &ports)?;
        (command, Some(relays))
    } else {
        (runtime.command(), None)
    };
    let mut child = command
        .arg("run")
        .arg("--bundle")
        .arg(&bundle)
        .arg("--pid-file")
        .arg(bundle.join("pid"))
        .arg(id)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let mut out_buffer = vec![0; BUFFER_SIZE];
    let mut err_buffer = vec![0; BUFFER_SIZE];
    let mut open = (true, true);
    let mut diagnostics = Vec::new();
    let transfer = async {
        while open.0 || open.1 {
            let (kind, count, buffer) = tokio::select! {
                result = stdout.read(&mut out_buffer), if open.0 => (1, result?, &out_buffer),
                result = stderr.read(&mut err_buffer), if open.1 => (2, result?, &err_buffer),
            };
            if count == 0 {
                if kind == 1 {
                    open.0 = false;
                } else {
                    open.1 = false;
                }
                continue;
            }
            if kind == 2 && !runtime.ready(id) {
                diagnostics.extend_from_slice(
                    &buffer[..count.min(4096usize.saturating_sub(diagnostics.len()))],
                );
            }
            let mut header = [kind, 0, 0, 0, 0, 0, 0, 0];
            header[4..].copy_from_slice(&(count as u32).to_be_bytes());
            output.write_all(&header).await?;
            output.write_all(&buffer[..count]).await?;
            output.flush().await?;
        }
        Ok::<_, io::Error>(())
    };
    let watchdog = async {
        tokio::time::timeout(Duration::from_secs(15), async {
            while !runtime.ready(id) {
                tokio::time::sleep(super::stream::POLL).await;
            }
        })
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                "OCI runtime did not create a PID file in time",
            )
        })?;
        store.mark_running(id).map_err(io::Error::other)?;
        if let Some(check) = health
            && let Err(error) = check.watch(runtime, store, id).await
        {
            eprintln!("rdockerd: healthcheck for {id} failed: {error}");
        }
        std::future::pending::<io::Result<()>>().await
    };
    let transfer = tokio::select! {
        result = transfer => result,
        result = watchdog => result,
    };
    if let Err(error) = transfer {
        let _ = runtime.signal(id, "KILL").await;
        let _ = child.kill().await;
        if let Some(relays) = relays.as_mut() {
            relays.shutdown().await;
        }
        return Err(error);
    }
    let status = child.wait().await;
    if let Some(relays) = relays.as_mut() {
        relays.shutdown().await;
    }
    let status = status?;
    let started = runtime.ready(id);
    let code = i64::from(
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
    );
    let failure = (!started).then(|| {
        let diagnostics = String::from_utf8_lossy(&diagnostics);
        format!(
            "OCI runtime did not start the container (exit {code}): {}",
            diagnostics.trim()
        )
    });
    Ok((code, started, failure))
}
