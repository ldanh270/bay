use rdocker_images::BlobStore;
use std::fs;
use std::io::{Cursor, ErrorKind};

const HELLO_DIGEST: &str =
    "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

#[test]
fn validated_blob_is_reused_at_its_content_address() {
    let directory = tempfile::tempdir().unwrap();
    let store = BlobStore::open(directory.path()).unwrap();
    let path = store
        .ingest(HELLO_DIGEST, 5, Cursor::new(b"hello"))
        .unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"hello");
    assert_eq!(
        path,
        directory
            .path()
            .join("sha256/2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824")
    );
    assert_eq!(
        store
            .ingest(HELLO_DIGEST, 5, Cursor::new(b"hello"))
            .unwrap(),
        path
    );
}

#[test]
fn invalid_payload_does_not_publish_a_blob() {
    let directory = tempfile::tempdir().unwrap();
    let store = BlobStore::open(directory.path()).unwrap();

    assert_eq!(
        store
            .ingest(HELLO_DIGEST, 5, Cursor::new(b"other"))
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(
        store
            .ingest(HELLO_DIGEST, 4, Cursor::new(b"hello"))
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(
        store
            .ingest("sha256:../../outside", 5, Cursor::new(b"hello"))
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        fs::read_dir(directory.path().join("sha256"))
            .unwrap()
            .count(),
        0
    );
}
