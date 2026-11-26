use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use rdocker_engine_api::{EngineState, router};
use rdocker_state::{ImageRecord, Store};
use serde_json::Value;
use std::sync::Arc;
use tower::ServiceExt;

async fn request(method: Method, path: &str) -> axum::response::Response {
    call(&router(state()), method, path).await
}

fn state() -> EngineState {
    #[cfg(target_os = "linux")]
    let blobs = tempfile::tempdir().unwrap();
    EngineState {
        store: Arc::new(Store::open(":memory:").unwrap()),
        id: "engine-under-test".into(),
        #[cfg(target_os = "linux")]
        blobs: rdocker_images::BlobStore::open(blobs.path()).unwrap(),
        #[cfg(target_os = "linux")]
        runtime: None,
    }
}

async fn call(router: &axum::Router, method: Method, path: &str) -> axum::response::Response {
    router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn json(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap()
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn wait_returns_the_first_exit_even_if_the_container_has_started_again() {
    let state = state();
    let store = Arc::clone(&state.store);
    let id = "container-under-test";
    assert!(store.reserve_container(id, "web", "alpine", "{}").unwrap());
    store.publish_container(id).unwrap();
    assert!(store.claim_start(id).unwrap());
    store.mark_running(id).unwrap();
    let response = call(&router(state), Method::POST, "/containers/web/wait").await;
    assert_eq!(response.status(), StatusCode::OK);

    store.finish_container(id, 42, true, None, false).unwrap();
    assert!(store.claim_start(id).unwrap());
    store.mark_running(id).unwrap();
    store.finish_container(id, 7, true, None, false).unwrap();
    assert_eq!(json(response).await["StatusCode"], 42);
}

#[tokio::test]
async fn head_ping_advertises_the_linux_api_for_negotiation() {
    let response = request(Method::HEAD, "/_ping").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["api-version"], "1.40");
    assert_eq!(response.headers()["ostype"], "linux");
    assert!(
        to_bytes(response.into_body(), 65536)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn get_ping_has_the_docker_health_response() {
    let response = request(Method::GET, "/_ping").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(to_bytes(response.into_body(), 65536).await.unwrap(), "OK");
}

#[tokio::test]
async fn versioned_version_and_info_describe_the_engine() {
    let version = request(Method::GET, "/v1.40/version").await;
    assert_eq!(version.status(), StatusCode::OK);
    let version = json(version).await;
    assert_eq!(version["ApiVersion"], "1.40");
    assert_eq!(version["Platform"]["Name"], "rdocker");

    let info = request(Method::GET, "/v1.40/info").await;
    assert_eq!(info.status(), StatusCode::OK);
    let info = json(info).await;
    assert_eq!(info["ID"], "engine-under-test");
    assert_eq!(info["OSType"], "linux");
    assert_eq!(info["ContainersRunning"], 0);
}

#[tokio::test]
async fn unsupported_version_and_unknown_route_use_docker_error_envelopes() {
    for path in ["/v1.39/info", "/v1.56/info"] {
        let response = request(Method::GET, path).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert!(
            json(response).await["message"]
                .as_str()
                .unwrap()
                .contains("1.40")
        );
    }
    let response = request(Method::GET, "/v1.40/missing").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(json(response).await["message"].is_string());
}

#[tokio::test]
async fn engine_lists_no_images_in_an_empty_store() {
    let response = request(Method::GET, "/v1.40/images/json").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await, serde_json::json!([]));
}

#[tokio::test]
async fn tagging_and_removing_one_reference_keeps_the_same_image_at_other_tags() {
    let state = state();
    state
        .store
        .tag_image(&ImageRecord {
            reference: "docker.io/library/demo:latest".to_owned(),
            id: "sha256:demo".to_owned(),
            manifest_digest: "sha256:manifest".to_owned(),
            config_json: "{}".to_owned(),
            manifest_json: "{}".to_owned(),
            size: 8,
        })
        .unwrap();
    let api = router(state);

    let tag = call(
        &api,
        Method::POST,
        "/v1.40/images/demo/tag?repo=demo&tag=keep",
    )
    .await;
    assert_eq!(tag.status(), StatusCode::CREATED);
    let conflict = call(&api, Method::DELETE, "/v1.40/images/sha256:demo").await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    let remove = call(&api, Method::DELETE, "/v1.40/images/demo:latest").await;
    assert_eq!(
        json(remove).await,
        serde_json::json!([{"Untagged": "demo:latest"}])
    );

    let kept = call(&api, Method::GET, "/v1.40/images/demo:keep/json").await;
    assert_eq!(json(kept).await["Id"], "sha256:demo");
    let removed = call(&api, Method::GET, "/v1.40/images/demo:latest/json").await;
    assert_eq!(removed.status(), StatusCode::NOT_FOUND);
}
