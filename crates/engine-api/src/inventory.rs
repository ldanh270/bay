//! Engine inventory for resource types outside the current runtime profile.

use crate::{EngineState, error};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;

pub(crate) fn routes() -> Router<EngineState> {
    // Compose lists networks even for projects using network_mode: none.
    Router::new()
        .route("/networks", get(|| async { Json(json!([])) }))
        .route("/networks/create", post(network_unavailable))
}

async fn network_unavailable() -> Response {
    error(
        StatusCode::NOT_IMPLEMENTED,
        "network creation is not supported. Use network_mode: none",
    )
}
