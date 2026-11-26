use rdocker_state::{ImageRecord, Store};

fn image(reference: &str, id: &str) -> ImageRecord {
    ImageRecord {
        reference: reference.to_owned(),
        id: id.to_owned(),
        manifest_digest: "sha256:manifest".to_owned(),
        config_json: "{}".to_owned(),
        manifest_json: "{}".to_owned(),
        size: 9,
    }
}

#[test]
fn changing_a_tag_does_not_change_other_image_references() {
    let store = Store::open(":memory:").unwrap();
    store
        .tag_image(&image("alpine:latest", "sha256:old"))
        .unwrap();
    store
        .tag_image(&image("alpine:stable", "sha256:old"))
        .unwrap();
    assert_eq!(store.image_count().unwrap(), 1);
    store
        .tag_image(&image("alpine:latest", "sha256:new"))
        .unwrap();
    assert_eq!(store.image_count().unwrap(), 2);

    assert_eq!(
        store.images().unwrap(),
        [
            image("alpine:latest", "sha256:new"),
            image("alpine:stable", "sha256:old"),
        ]
    );
}
