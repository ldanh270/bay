#![cfg(target_os = "linux")]

use rdocker_images::{BlobStore, registry};

#[tokio::test]
async fn pull_rejects_an_invalid_reference_before_network_io() {
    let directory = tempfile::tempdir().unwrap();
    let store = BlobStore::open(directory.path()).unwrap();
    let result = registry::pull(
        &store,
        "../invalid image",
        &registry::RegistryAuth::Anonymous,
    )
    .await;
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
}
