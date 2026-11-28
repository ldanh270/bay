use crate::{EngineState, error, images};
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use oci_spec::distribution::Reference;
use rdocker_builder::{BuildRequest, CachedImage, compile, solve};
use rdocker_state::ImageRecord;
use serde_json::json;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::Semaphore;

static BUILD_SLOTS: Semaphore = Semaphore::const_new(2);

struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub async fn build(
    State(state): State<EngineState>,
    request: Result<Json<BuildRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(request) => request,
        Err(failure) => return error(StatusCode::BAD_REQUEST, &failure.body_text()),
    };
    if !request.context.is_absolute() || !request.dockerfile.is_absolute() {
        return error(
            StatusCode::BAD_REQUEST,
            "build context and Dockerfile paths must be absolute",
        );
    }
    let Ok(tag) = request.tag.parse::<Reference>() else {
        return error(StatusCode::BAD_REQUEST, "invalid build image tag");
    };
    if tag.digest().is_some() {
        return error(
            StatusCode::BAD_REQUEST,
            "build image tag cannot contain a digest",
        );
    }
    let Some(runtime) = state.runtime else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "build runtime is unavailable",
        );
    };
    let Ok(permit) = BUILD_SLOTS.acquire().await else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "build workers are unavailable",
        );
    };
    let cancel = Cancel(Arc::default());
    let canceled = cancel.0.clone();
    let executor = tokio::runtime::Handle::current();
    let store = state.store.clone();
    let result_tag = request.tag.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let graph = compile(&request)?;
        let lookup = |name: &str| {
            images::resolve(&store, name)
                .map_err(io::Error::other)
                .map(|record| {
                    record.map(|record| CachedImage {
                        id: record.id,
                        config_json: record.config_json,
                        manifest_json: record.manifest_json,
                    })
                })
        };
        executor.block_on(solve(
            &request,
            &graph,
            &state.blobs,
            &runtime.build_root(),
            runtime.youki_path(),
            lookup,
            &canceled,
        ))
    })
    .await;
    let image = match result {
        Ok(Ok(image)) => image,
        Ok(Err(failure)) => {
            let status = match failure.kind() {
                io::ErrorKind::InvalidInput
                | io::ErrorKind::NotFound
                | io::ErrorKind::PermissionDenied => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            return error(status, &format!("image build failed: {failure}"));
        }
        Err(failure) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("build worker failed: {failure}"),
            );
        }
    };
    let image = ImageRecord {
        id: image.id,
        reference: tag.whole(),
        manifest_digest: image.manifest_digest,
        config_json: image.config_json,
        manifest_json: image.manifest_json,
        size: image.size,
    };
    if state.store.tag_image(&image).is_err() {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to publish built image",
        );
    }
    Json(json!({"image_id": image.id, "tag": result_tag})).into_response()
}
