use rdocker_images::{BlobStore, rootfs::apply_layer};
use rdocker_runtime::{
    Process,
    bundle::{BindMount, write_rootless_with_mounts},
};
use rdocker_state::{ImageRecord, Store};
use serde::Deserialize;
use std::collections::HashMap;
use std::os::unix::process::{CommandExt, ExitStatusExt};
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

    pub(super) fn prepare(
        &self,
        id: &str,
        blobs: &BlobStore,
        image: &ImageRecord,
        process: &Process,
        read_only: bool,
        mounts: &[BindMount],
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
        // These syscalls take no arguments and read the caller's effective IDs.
        let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
        write_rootless_with_mounts(&bundle, process, uid, gid, read_only, mounts)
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
    let (code, started, mut error) = match run(runtime, store, id).await {
        Ok((code, started, diagnostics)) => (code, started, diagnostics),
        Err(error) => (125, false, Some(error.to_string())),
    };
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
    Ok(())
}

async fn run(
    runtime: &Runtime,
    store: &Store,
    id: &str,
) -> io::Result<(i64, bool, Option<String>)> {
    runtime.delete_oci(id).await?;
    let bundle = runtime.bundle(id);
    let mut output = tokio::fs::OpenOptions::new()
        .append(true)
        .open(bundle.join("stream"))
        .await?;
    let mut child = runtime
        .command()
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
        std::future::pending::<io::Result<()>>().await
    };
    let transfer = tokio::select! {
        result = transfer => result,
        result = watchdog => result,
    };
    if let Err(error) = transfer {
        let _ = runtime.signal(id, "KILL").await;
        let _ = child.kill().await;
        return Err(error);
    }
    let status = child.wait().await?;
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
