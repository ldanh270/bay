use rdocker_state::Store;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};

pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let mut path = default_socket();
    let mut data = default_data_root();
    let mut monitor = None;
    let mut gateway = None;
    while let Some(flag) = args.next() {
        if flag == OsStr::new("--help") {
            println!("Usage: rdockerd [--socket PATH] [--data-root PATH]");
            return Ok(());
        }
        if flag == OsStr::new("--monitor") {
            monitor = Some(args.next().ok_or("--monitor requires a container ID")?);
            continue;
        }
        if flag == OsStr::new("--network-gateway") {
            gateway = Some(
                args.next()
                    .ok_or("--network-gateway requires a network ID")?,
            );
            continue;
        }
        if flag == OsStr::new("--network-hook") {
            let address = args.next().ok_or("--network-hook requires an address")?;
            let interface = args
                .next()
                .ok_or("--network-hook requires an interface ID")?;
            rdocker_engine_api::run_hook(
                address.to_str().ok_or("invalid hook address")?.parse()?,
                interface.to_str().ok_or("invalid hook interface")?,
            )?;
            return Ok(());
        }
        let target = match flag.to_str() {
            Some("--socket") => &mut path,
            Some("--data-root") => &mut data,
            _ => return Err("usage: rdockerd [--socket PATH] [--data-root PATH]".into()),
        };
        *target = PathBuf::from(args.next().ok_or("option requires an absolute path")?);
    }

    private_directory(&data)?;
    if let Some(id) = gateway {
        rdocker_engine_api::run_gateway(&data, id.to_str().ok_or("invalid network ID")?).await?;
        return Ok(());
    }
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let store = Arc::new(Store::open(data.join("engine.sqlite3"))?);
    let runtime = rdocker_engine_api::Runtime::open(&data, env::current_exe()?)?;
    if let Some(id) = monitor {
        rdocker_engine_api::monitor(&runtime, &store, id.to_str().ok_or("invalid container ID")?)
            .await?;
        return Ok(());
    }
    let engine_id = store.engine_id()?;
    let (listener, _socket) = bind(&path)?;
    eprintln!("rdockerd: listening on {}", path.display());
    let engine = rdocker_engine_api::EngineState {
        id: engine_id.into(),
        store,
        blobs: rdocker_images::BlobStore::open(data.join("blobs"))?,
        runtime: Some(runtime),
    };
    axum::serve(listener, rdocker_engine_api::router(engine))
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = terminate.recv() => {},
                _ = interrupt.recv() => {},
            }
        })
        .await?;
    Ok(())
}

fn default_data_root() -> PathBuf {
    if let Some(directory) = env::var_os("XDG_STATE_HOME").filter(|path| !path.is_empty()) {
        return PathBuf::from(directory).join("rdocker");
    }
    // geteuid takes no arguments and has no memory safety preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return PathBuf::from("/var/lib/rdocker");
    }
    env::var_os("HOME")
        .filter(|path| !path.is_empty())
        .map_or_else(
            || PathBuf::from("/var/lib/rdocker"),
            |home| PathBuf::from(home).join(".local/state/rdocker"),
        )
}

fn default_socket() -> PathBuf {
    env::var_os("XDG_RUNTIME_DIR")
        .filter(|path| !path.is_empty())
        .map_or_else(|| PathBuf::from("/run/rdocker"), PathBuf::from)
        .join("rdocker.sock")
}

fn bind(path: &Path) -> io::Result<(UnixListener, SocketFile)> {
    let parent = path
        .parent()
        .filter(|_| path.is_absolute() && path.file_name().is_some())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected an absolute socket path",
            )
        })?;
    private_directory(parent)?;

    let listener = UnixListener::bind(path)?;
    let metadata = fs::symlink_metadata(path)?;
    let socket = SocketFile {
        path: path.to_owned(),
        device: metadata.dev(),
        inode: metadata.ino(),
    };
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok((listener, socket))
}

fn private_directory(path: &Path) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected an absolute directory path",
        ));
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    let directory = fs::symlink_metadata(path)?;
    // geteuid takes no arguments and has no memory safety preconditions.
    let uid = unsafe { libc::geteuid() };
    if !directory.is_dir() || directory.uid() != uid || directory.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "directory must be private and owned by the current user: {}",
                path.display()
            ),
        ));
    }
    Ok(())
}

struct SocketFile {
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl Drop for SocketFile {
    fn drop(&mut self) {
        if let Ok(metadata) = fs::symlink_metadata(&self.path)
            && metadata.file_type().is_socket()
            && metadata.dev() == self.device
            && metadata.ino() == self.inode
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}
