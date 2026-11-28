use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::fs;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use axum::extract::{Path as RoutePath, State, rejection::JsonRejection};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, SecondsFormat, Utc};
use rdocker_state::VolumeRecord;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{EngineState, error};

pub(crate) fn routes() -> Router<EngineState> {
    Router::new()
        .route("/volumes", get(list))
        .route("/volumes/{name}", get(inspect).delete(remove))
        .route(
            "/volumes/create",
            post(create).get(inspect_create).delete(remove_create),
        )
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CreateVolume {
    name: Option<String>,
    driver: Option<String>,
    driver_opts: Option<BTreeMap<String, String>>,
    labels: Option<BTreeMap<String, String>>,
}

async fn create(
    State(state): State<EngineState>,
    payload: Result<Json<CreateVolume>, JsonRejection>,
) -> Response {
    let Ok(Json(request)) = payload else {
        return error(StatusCode::BAD_REQUEST, "invalid volume configuration");
    };
    let Some(root) = state.runtime.as_ref().map(|runtime| runtime.volume_root()) else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "volume storage is unavailable",
        );
    };
    if request
        .driver
        .as_deref()
        .is_some_and(|driver| !matches!(driver, "" | "local"))
        || request
            .driver_opts
            .is_some_and(|options| !options.is_empty())
    {
        return error(
            StatusCode::BAD_REQUEST,
            "only the local volume driver without options is supported",
        );
    }
    let Some(name) = request.name.filter(|name| valid_name(name)) else {
        return error(
            StatusCode::BAD_REQUEST,
            "an explicit valid volume name is required",
        );
    };
    let labels = json!(request.labels.unwrap_or_default()).to_string();
    match tokio::task::spawn_blocking(move || -> Result<Value, ()> {
        for path in [&root, &root.join(&name)] {
            secure_directory(path).map_err(|_| ())?;
        }
        let _lock = lock(&root, &name).map_err(|_| ())?;
        let exists = state.store.local_volume(&name).map_err(|_| ())?.is_some();
        repair(&root, &name, exists).map_err(|_| ())?;
        secure_directory(&mountpoint(&root, &name)).map_err(|_| ())?;
        let record = state
            .store
            .create_local_volume(&name, &labels)
            .map_err(|_| ())?;
        Ok(describe(&root, &record))
    })
    .await
    {
        Ok(Ok(volume)) => (StatusCode::CREATED, Json(volume)).into_response(),
        _ => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to create local volume",
        ),
    }
}

async fn remove(State(state): State<EngineState>, RoutePath(name): RoutePath<String>) -> Response {
    remove_name(state, name).await
}

async fn remove_create(State(state): State<EngineState>) -> Response {
    remove_name(state, "create".into()).await
}

async fn remove_name(state: EngineState, name: String) -> Response {
    let Some(root) = state.runtime.as_ref().map(|runtime| runtime.volume_root()) else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "volume storage is unavailable",
        );
    };
    if !valid_name(&name) {
        return error(StatusCode::BAD_REQUEST, "invalid volume name");
    }
    let result = tokio::task::spawn_blocking(move || -> Result<_, String> {
        if !root.join(&name).is_dir() {
            return if state
                .store
                .local_volume(&name)
                .map_err(|error| error.to_string())?
                .is_none()
            {
                Ok(None)
            } else {
                Err("volume directory is missing".into())
            };
        }
        let _guard = lock(&root, &name).map_err(|error| error.to_string())?;
        let data = mountpoint(&root, &name);
        let retired = root.join(&name).join("_retired");
        let exists = state
            .store
            .local_volume(&name)
            .map_err(|error| error.to_string())?
            .is_some();
        repair(&root, &name, exists).map_err(|error| error.to_string())?;
        let result = state
            .store
            .remove_local_volume(&name, || fs::rename(&data, &retired));
        match result {
            Ok(Some(true)) => {
                remove_tree(&retired).map_err(|error| error.to_string())?;
                Ok(Some(true))
            }
            Ok(result) => Ok(result),
            Err(error) => {
                repair(&root, &name, true)
                    .map_err(|recovery| format!("{error}; volume recovery failed: {recovery}"))?;
                Err(error.to_string())
            }
        }
    })
    .await;
    match result {
        Ok(Ok(Some(true))) => StatusCode::NO_CONTENT.into_response(),
        Ok(Ok(Some(false))) => error(StatusCode::CONFLICT, "volume is in use"),
        Ok(Ok(None)) => error(StatusCode::NOT_FOUND, "no such volume"),
        Ok(Err(message)) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("unable to remove volume: {message}"),
        ),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "volume removal interrupted",
        ),
    }
}

async fn inspect(State(state): State<EngineState>, RoutePath(name): RoutePath<String>) -> Response {
    inspect_name(state, &name)
}

async fn inspect_create(State(state): State<EngineState>) -> Response {
    inspect_name(state, "create")
}

fn inspect_name(state: EngineState, name: &str) -> Response {
    let Some(root) = state.runtime.as_ref().map(|runtime| runtime.volume_root()) else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "volume storage is unavailable",
        );
    };
    match state.store.local_volume(name) {
        Ok(Some(volume)) => Json(describe(&root, &volume)).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, &format!("no such volume: {name}")),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to inspect volume",
        ),
    }
}

async fn list(State(state): State<EngineState>) -> Response {
    let Some(root) = state.runtime.as_ref().map(|runtime| runtime.volume_root()) else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "volume storage is unavailable",
        );
    };
    match state.store.local_volumes() {
        Ok(volumes) => {
            let volumes: Vec<_> = volumes
                .iter()
                .map(|record| describe(&root, record))
                .collect();
            Json(json!({"Volumes": volumes, "Warnings": []})).into_response()
        }
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "unable to list volumes"),
    }
}

pub(crate) fn valid_name(name: &str) -> bool {
    name.len() <= 255
        && name.starts_with(|ch: char| ch.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

fn secure_directory(path: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(error)
            if error.kind() == io::ErrorKind::AlreadyExists
                && fs::symlink_metadata(path)?.is_dir() =>
        {
            Ok(())
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn lock(root: &Path, name: &str) -> io::Result<fs::File> {
    let directory = root.join(name);
    if !fs::symlink_metadata(&directory)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid volume directory",
        ));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(directory.join(".lock"))?;
    loop {
        // The descriptor belongs to `file` until it is dropped, which releases the lock.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
            return Ok(file);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

pub(crate) fn recover(root: &Path, name: &str, exists: bool) -> io::Result<()> {
    let _guard = lock(root, name)?;
    repair(root, name, exists)
}

fn repair(root: &Path, name: &str, exists: bool) -> io::Result<()> {
    let retired = root.join(name).join("_retired");
    let data = mountpoint(root, name);
    match fs::symlink_metadata(&retired) {
        Ok(metadata) if metadata.is_dir() => {
            if exists && !data.exists() {
                fs::rename(retired, data)
            } else {
                remove_tree(&retired)
            }
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid retired volume directory",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn mountpoint(root: &Path, name: &str) -> PathBuf {
    root.join(name).join("_data")
}

/// Removes a retired volume tree without following symlinks and ensures
/// read-only subdirectories can be traversed and unlinked.
fn remove_tree(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid volume tree path"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid volume tree name"))?;
    let parent_dir = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(parent)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let root_name = c_name(name.as_bytes())?;
    let Some(root_fd) = open_dir_writable(parent_dir.as_raw_fd(), &root_name)? else {
        return Ok(());
    };
    struct Frame {
        dir: OwnedFd,
        name: CString,
        entries: Vec<CString>,
    }
    let initial_entries = read_dir_entries(&root_fd)?;
    let mut stack = vec![Frame {
        dir: root_fd,
        name: root_name,
        entries: initial_entries,
    }];
    while let Some(frame) = stack.last_mut() {
        if let Some(entry_name) = frame.entries.pop() {
            let mut stat = MaybeUninit::<libc::stat>::uninit();
            if unsafe {
                libc::fstatat(
                    frame.dir.as_raw_fd(),
                    entry_name.as_ptr(),
                    stat.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } != 0
            {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::NotFound {
                    continue;
                }
                return Err(error);
            }
            let stat = unsafe { stat.assume_init() };
            if (stat.st_mode & libc::S_IFMT) == libc::S_IFDIR {
                if let Some(child_fd) = open_dir_writable(frame.dir.as_raw_fd(), &entry_name)? {
                    let entries = read_dir_entries(&child_fd)?;
                    stack.push(Frame {
                        dir: child_fd,
                        name: entry_name,
                        entries,
                    });
                }
            } else if unsafe { libc::unlinkat(frame.dir.as_raw_fd(), entry_name.as_ptr(), 0) } != 0
            {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::NotFound {
                    return Err(error);
                }
            }
        } else {
            let finished = stack.pop().expect("active directory frame");
            drop(finished.dir);
            let parent_fd = stack
                .last()
                .map_or(parent_dir.as_raw_fd(), |parent| parent.dir.as_raw_fd());
            if unsafe { libc::unlinkat(parent_fd, finished.name.as_ptr(), libc::AT_REMOVEDIR) } != 0
            {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::NotFound {
                    return Err(error);
                }
            }
        }
    }
    Ok(())
}

fn c_name(bytes: &[u8]) -> io::Result<CString> {
    CString::new(bytes)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid file name in volume"))
}

fn open_dir_writable(parent_fd: RawFd, name: &CStr) -> io::Result<Option<OwnedFd>> {
    let mut stat = MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            parent_fd,
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(error);
    }
    let stat = unsafe { stat.assume_init() };
    if (stat.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "retired volume entry is not a directory",
        ));
    }
    // Safe: fstatat(AT_SYMLINK_NOFOLLOW) just confirmed this entry is a real directory.
    if (stat.st_mode & 0o700) != 0o700
        && unsafe { libc::fchmodat(parent_fd, name.as_ptr(), 0o700, 0) } != 0
    {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe {
        libc::openat(
            parent_fd,
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(error);
    }
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    if unsafe { libc::fchmod(owned.as_raw_fd(), 0o700) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(owned))
}

fn read_dir_entries(dir: &OwnedFd) -> io::Result<Vec<CString>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
        entries.push(c_name(entry?.file_name().as_bytes())?);
    }
    Ok(entries)
}

fn describe(root: &Path, record: &VolumeRecord) -> Value {
    let created = DateTime::<Utc>::from_timestamp(record.created, 0)
        .map(|timestamp| timestamp.to_rfc3339_opts(SecondsFormat::Secs, true));
    let labels = serde_json::from_str::<Value>(&record.labels_json).unwrap_or_else(|_| json!({}));
    json!({"Name": record.name, "Driver": "local", "Mountpoint": mountpoint(root, &record.name),
        "Scope": "local", "Options": {}, "Labels": labels, "CreatedAt": created})
}
