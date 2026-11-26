//! Engine inventory for resource types outside the current runtime profile.

use crate::{EngineState, error};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

pub(crate) fn routes() -> Router<EngineState> {
    // Compose lists both resource types even for a project using neither.
    Router::new()
        .route("/networks", get(|| async { Json(json!([])) }))
        .route("/networks/create", post(network_unavailable))
        .route("/volumes", get(volumes))
        .route("/volumes/create", post(volume_unavailable))
}

async fn volumes() -> Json<Value> {
    Json(json!({"Volumes": [], "Warnings": []}))
}

async fn network_unavailable() -> Response {
    error(
        StatusCode::NOT_IMPLEMENTED,
        "network creation is not supported. Use network_mode: none",
    )
}

async fn volume_unavailable() -> Response {
    error(
        StatusCode::NOT_IMPLEMENTED,
        "volume creation is not supported",
    )
}
