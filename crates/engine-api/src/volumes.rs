use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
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
        .route("/volumes/{name}", get(inspect))
        .route("/volumes/create", post(create).get(inspect_create))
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
        for path in [&root, &root.join(&name), &mountpoint(&root, &name)] {
            secure_directory(path).map_err(|_| ())?;
        }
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

pub(crate) fn mountpoint(root: &Path, name: &str) -> PathBuf {
    root.join(name).join("_data")
}

fn describe(root: &Path, record: &VolumeRecord) -> Value {
    let created = DateTime::<Utc>::from_timestamp(record.created, 0)
        .map(|timestamp| timestamp.to_rfc3339_opts(SecondsFormat::Secs, true));
    let labels = serde_json::from_str::<Value>(&record.labels_json).unwrap_or_else(|_| json!({}));
    json!({"Name": record.name, "Driver": "local", "Mountpoint": mountpoint(root, &record.name),
        "Scope": "local", "Options": {}, "Labels": labels, "CreatedAt": created})
}
