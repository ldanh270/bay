#![cfg(target_os = "linux")]

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use rdocker_engine_api::{EngineState, Runtime, router};
use rdocker_images::{BlobStore, rootfs::apply_layer};
use rdocker_state::Store;
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use tower::ServiceExt;

#[tokio::test]
async fn publishes_multistage_builds_and_preserves_the_tag_after_failure() {
    let root = tempfile::tempdir().unwrap();
    let context = root.path().join("context");
    fs::create_dir(&context).unwrap();
    let inputs = context.join("inputs");
    fs::create_dir(&inputs).unwrap();
    let dockerfile = context.join("Containerfile");
    fs::write(inputs.join("payload"), "hello\n").unwrap();
    fs::write(inputs.join("ignored"), "private\n").unwrap();
    fs::write(context.join(".dockerignore"), "inputs/ignored\n").unwrap();
    let recipe = r#"
FROM scratch AS source
COPY inputs/ /source/
FROM scratch AS result
ARG GREETING
COPY --from=source /source/ /app/
LABEL greeting="$GREETING"
CMD ["cat", "/app/payload"]
FROM busybox AS unused
RUN false
"#;
    fs::write(&dockerfile, recipe).unwrap();
    let blobs = BlobStore::open(root.path().join("blobs")).unwrap();
    let store = Arc::new(Store::open(":memory:").unwrap());
    let app = router(EngineState {
        id: "builder-under-test".into(),
        store: store.clone(),
        blobs: blobs.clone(),
        runtime: Some(Runtime::open(root.path(), std::env::current_exe().unwrap()).unwrap()),
    });
    let build = || {
        app.clone().oneshot(
            Request::post("/rdocker/v1/build")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "context": context,
                        "dockerfile": dockerfile,
                        "tag": "build-test:latest",
                        "target": "result",
                        "args": {"GREETING": "hi"}
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
    };
    let response = build().await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 65536).await.unwrap();
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let result: Value = serde_json::from_slice(&body).unwrap();
    let record = store.images().unwrap().pop().unwrap();
    assert_eq!(result["image_id"], record.id);
    assert_eq!(result["tag"], "build-test:latest");
    let config: Value = serde_json::from_str(&record.config_json).unwrap();
    assert_eq!(config["config"]["Labels"]["greeting"], "hi");
    assert_eq!(config["config"]["Cmd"], json!(["cat", "/app/payload"]));
    let manifest: Value = serde_json::from_str(&record.manifest_json).unwrap();
    let extracted = root.path().join("extracted");
    fs::create_dir(&extracted).unwrap();
    for layer in manifest["layers"].as_array().unwrap() {
        let path = blobs.path(layer["digest"].as_str().unwrap()).unwrap();
        apply_layer(&extracted, &path, layer["mediaType"].as_str().unwrap()).unwrap();
    }
    assert_eq!(
        fs::read_to_string(extracted.join("app/payload")).unwrap(),
        "hello\n"
    );
    assert!(!extracted.join("app/ignored").exists());
    let cache = root.path().join("builder/cache");
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 2);
    fs::write(inputs.join("ignored"), "changed").unwrap();
    fs::write(context.join("unrelated"), "irrelevant to COPY").unwrap();
    let response = build().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 2);
    assert_eq!(store.images().unwrap(), vec![record.clone()]);
    fs::write(inputs.join("payload"), "updated\n").unwrap();
    assert_eq!(build().await.unwrap().status(), StatusCode::OK);
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 4);
    let updated = store.images().unwrap().pop().unwrap();
    assert_ne!(updated.id, record.id);
    fs::write(
        &dockerfile,
        recipe.replace("/source/ /app/", "/missing /app/"),
    )
    .unwrap();
    assert_eq!(build().await.unwrap().status(), StatusCode::BAD_REQUEST);
    assert_eq!(store.images().unwrap(), vec![updated]);
}
