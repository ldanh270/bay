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
async fn named_volume_creation_is_idempotent_and_persists_labels() {
    let root = tempfile::tempdir().unwrap();
    let database = root.path().join("engine.sqlite3");
    let open_router = || {
        router(EngineState {
            store: Arc::new(Store::open(&database).unwrap()),
            id: "engine-under-test".into(),
            blobs: rdocker_images::BlobStore::open(root.path().join("blobs")).unwrap(),
            runtime: Some(
                rdocker_engine_api::Runtime::open(root.path(), std::env::current_exe().unwrap())
                    .unwrap(),
            ),
        })
    };
    let app = open_router();
    for project in ["first", "ignored-on-retry"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/volumes/create")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "Name": "database", "Driver": "local",
                "Labels": { "com.docker.compose.project": project } })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let volume = json(response).await;
        assert_eq!(volume["Name"], "database");
        assert_eq!(volume["Labels"]["com.docker.compose.project"], "first");
        let mountpoint = std::path::Path::new(volume["Mountpoint"].as_str().unwrap());
        assert!(mountpoint.starts_with(root.path()) && mountpoint.is_dir());
    }
    drop(app);
    let response = call(&open_router(), Method::GET, "/volumes/database").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        json(response).await["Labels"]["com.docker.compose.project"],
        "first"
    );
    let response = call(&open_router(), Method::GET, "/volumes").await;
    assert_eq!(json(response).await["Volumes"].as_array().unwrap().len(), 1);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn deleting_a_volume_removes_read_only_directories() {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};

    let root = tempfile::tempdir().unwrap();
    let api = router(EngineState {
        store: Arc::new(Store::open(":memory:").unwrap()),
        id: "engine-under-test".into(),
        blobs: rdocker_images::BlobStore::open(root.path().join("blobs")).unwrap(),
        runtime: Some(
            rdocker_engine_api::Runtime::open(root.path(), std::env::current_exe().unwrap())
                .unwrap(),
        ),
    });
    let response = api
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/volumes/create")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"Name":"database"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let volume = json(response).await;
    let data = std::path::Path::new(volume["Mountpoint"].as_str().unwrap());
    let nested = data.join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("contents"), b"volume data").unwrap();
    let external = tempfile::tempdir().unwrap();
    fs::write(external.path().join("contents"), b"external data").unwrap();
    symlink(external.path(), nested.join("external-link")).unwrap();
    fs::set_permissions(&nested, fs::Permissions::from_mode(0o000)).unwrap();
    fs::set_permissions(data, fs::Permissions::from_mode(0o555)).unwrap();

    let response = call(&api, Method::DELETE, "/volumes/database").await;
    let retired = data.with_file_name("_retired");
    if retired.exists() {
        // Let TempDir clean up the fixture even if volume removal failed.
        fs::set_permissions(&retired, fs::Permissions::from_mode(0o700)).unwrap();
        let retired_nested = retired.join("nested");
        if retired_nested.exists() {
            fs::set_permissions(retired_nested, fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(!retired.exists());
    assert_eq!(
        fs::read(external.path().join("contents")).unwrap(),
        b"external data"
    );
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
async fn native_client_namespace_serves_the_rdockerd_version() {
    let response = request(Method::GET, "/rdocker/v1/version").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["Platform"]["Name"], "rdocker");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn compose_labels_scope_container_lists_to_the_project_and_service() {
    let state = state();
    for (name, project, service) in [
        ("target-worker", "target", "worker"),
        ("target-sidecar", "target", "sidecar"),
        ("peer-worker", "peer", "worker"),
    ] {
        let config = serde_json::json!({"Labels": {
            "com.docker.compose.project": project,
            "com.docker.compose.service": service,
            "com.docker.compose.config-hash": "fixture"
        }});
        assert!(
            state
                .store
                .reserve_container(name, name, "alpine", &config.to_string())
                .unwrap()
        );
        state.store.publish_container(name).unwrap();
    }
    assert!(
        state
            .store
            .reserve_container("manual", "manual", "alpine", "{}")
            .unwrap()
    );
    state.store.publish_container("manual").unwrap();
    let app = router(state);
    for filters in [
        "%7B%22label%22%3A%5B%22com.docker.compose.project%3Dtarget%22%2C%22com.docker.compose.service%3Dworker%22%2C%22com.docker.compose.config-hash%22%5D%7D",
        "%7B%22label%22%3A%7B%22com.docker.compose.project%3Dtarget%22%3Atrue%2C%22com.docker.compose.service%3Dworker%22%3Atrue%7D%7D",
    ] {
        let response = call(
            &app,
            Method::GET,
            &format!("/v1.40/containers/json?all=1&filters={filters}"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json(response).await;
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert_eq!(body[0]["Id"], "target-worker");
    }
    let malformed = call(
        &app,
        Method::GET,
        "/v1.40/containers/json?all=1&filters=broken",
    )
    .await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    assert!(json(malformed).await["message"].is_string());
    let inspect = call(&app, Method::GET, "/v1.40/containers/target-worker/json").await;
    assert_eq!(
        json(inspect).await["NetworkSettings"]["Networks"],
        serde_json::json!({})
    );
}

#[tokio::test]
async fn get_ping_has_the_docker_health_response() {
    let response = request(Method::GET, "/_ping").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(to_bytes(response.into_body(), 65536).await.unwrap(), "OK");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn rename_preserves_identity_and_refuses_a_name_under_reservation() {
    let state = state();
    let store = &state.store;
    assert!(
        store
            .reserve_container("replacement", "temporary", "alpine", "{}")
            .unwrap()
    );
    store.publish_container("replacement").unwrap();
    assert!(
        store
            .reserve_container("pending", "reserved-name", "alpine", "{}")
            .unwrap()
    );
    let app = router(state);
    let blocked = call(
        &app,
        Method::POST,
        "/v1.40/containers/temporary/rename?name=reserved-name",
    )
    .await;
    assert_eq!(blocked.status(), StatusCode::CONFLICT);
    let renamed = call(
        &app,
        Method::POST,
        "/v1.40/containers/temporary/rename?name=worker",
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::NO_CONTENT);
    let old = call(&app, Method::GET, "/v1.40/containers/temporary/json").await;
    assert_eq!(old.status(), StatusCode::NOT_FOUND);
    let new = call(&app, Method::GET, "/v1.40/containers/worker/json").await;
    assert_eq!(json(new).await["Id"], "replacement");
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
