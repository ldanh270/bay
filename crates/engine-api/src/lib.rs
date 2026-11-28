use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rdocker_state::Store;
use serde_json::{Value, json};
use std::sync::Arc;

#[cfg(target_os = "linux")]
mod build;
#[cfg(target_os = "linux")]
mod containers;
mod images;
#[cfg(target_os = "linux")]
mod volumes;
#[cfg(target_os = "linux")]
pub use containers::{Runtime, monitor, run_gateway, run_hook};

const API_VERSION: &str = "1.40";

#[derive(Clone)]
pub struct EngineState {
    pub store: Arc<Store>,
    pub id: Arc<str>,
    #[cfg(target_os = "linux")]
    pub blobs: rdocker_images::BlobStore,
    #[cfg(target_os = "linux")]
    pub runtime: Option<Runtime>,
}

pub fn router(state: EngineState) -> Router {
    let engine = Router::new()
        .route("/_ping", get(ping))
        .route("/version", get(version))
        .route("/info", get(info))
        .route("/images/json", get(images::list))
        .route(
            "/images/{*name}",
            get(images::inspect)
                .post(images::tag)
                .delete(images::remove),
        )
        .method_not_allowed_fallback(method_not_allowed);
    #[cfg(target_os = "linux")]
    let engine = engine
        .route("/images/create", axum::routing::post(images::pull))
        .route("/images/get", get(images::save))
        .merge(volumes::routes())
        .merge(containers::routes());

    let native = engine.clone();
    #[cfg(target_os = "linux")]
    let native = native.route("/build", axum::routing::post(build::build));

    Router::new()
        .merge(engine.clone())
        .nest(&format!("/v{API_VERSION}"), engine)
        .nest("/rdocker/v1", native)
        .fallback(unknown_route)
        .with_state(state)
}

async fn ping() -> (HeaderMap, &'static str) {
    let mut headers = HeaderMap::new();
    headers.insert("api-version", HeaderValue::from_static(API_VERSION));
    headers.insert("ostype", HeaderValue::from_static("linux"));
    headers.insert("docker-experimental", HeaderValue::from_static("false"));
    (headers, "OK")
}

async fn version() -> Json<Value> {
    Json(json!({
        "Platform": { "Name": "rdocker" },
        "Components": [{ "Name": "Engine", "Version": env!("CARGO_PKG_VERSION") }],
        "Version": env!("CARGO_PKG_VERSION"),
        "ApiVersion": API_VERSION,
        "MinAPIVersion": API_VERSION,
        "Os": "linux",
        "Arch": architecture(),
        "Experimental": false,
    }))
}

async fn info(State(state): State<EngineState>) -> Response {
    let images = match state.store.image_count() {
        Ok(count) => count,
        Err(_) => return error(StatusCode::INTERNAL_SERVER_ERROR, "image count unavailable"),
    };
    let containers = match state.store.containers() {
        Ok(containers) => containers,
        Err(_) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "container count unavailable",
            );
        }
    };
    let running = containers
        .iter()
        .filter(|container| container.status == "running")
        .count();
    Json(json!({
        "ID": state.id.as_ref(),
        "Name": "rdocker",
        "Containers": containers.len(),
        "ContainersRunning": running,
        "ContainersPaused": 0,
        "ContainersStopped": containers.len() - running,
        "Images": images,
        "OSType": "linux",
        "Architecture": std::env::consts::ARCH,
        "OperatingSystem": "Linux",
        "ServerVersion": env!("CARGO_PKG_VERSION"),
    }))
    .into_response()
}

fn architecture() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        architecture => architecture,
    }
}

async fn method_not_allowed() -> Response {
    error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
}

async fn unknown_route(request: Request) -> Response {
    let prefix = request
        .uri()
        .path()
        .trim_start_matches('/')
        .split('/')
        .next();
    if let Some(version) = prefix.and_then(|prefix| prefix.strip_prefix('v'))
        && let Some(requested) = parse_version(version)
        && requested != (1, 40)
    {
        let bound = if requested < (1, 40) {
            "minimum"
        } else {
            "maximum"
        };
        return error(
            StatusCode::BAD_REQUEST,
            &format!(
                "client version {version} is not supported. {bound} supported API version is {API_VERSION}"
            ),
        );
    }
    error(StatusCode::NOT_FOUND, "page not found")
}

fn parse_version(version: &str) -> Option<(u16, u16)> {
    let (major, minor) = version.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "message": message }))).into_response()
}
