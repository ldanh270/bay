//! Container naming rules and metadata updates.

use super::{EngineState, container, failure, internal, invalid, respond};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

pub(super) fn valid(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

#[derive(Deserialize)]
pub(super) struct RenameOptions {
    #[serde(default)]
    name: String,
}

/// Gives a container a new name while preserving its ID and OCI bundle.
pub(super) async fn rename(
    State(state): State<EngineState>,
    Path(source): Path<String>,
    Query(options): Query<RenameOptions>,
) -> Response {
    let result = (|| {
        if !valid(&options.name) {
            return Err(invalid("invalid container name"));
        }
        let record = container(&state.store, &source, false)?;
        if state
            .store
            .rename_container(&record.id, &options.name)
            .map_err(|_| internal("unable to rename container"))?
        {
            return Ok(StatusCode::NO_CONTENT);
        }
        let record = container(&state.store, &record.id, false)?;
        let message = if record.status == "removing" {
            "container removal is in progress".to_owned()
        } else {
            format!("container name {} is already in use", options.name)
        };
        Err(failure(StatusCode::CONFLICT, message))
    })();
    match result {
        Ok(status) => status.into_response(),
        Err(error) => respond(error),
    }
}
