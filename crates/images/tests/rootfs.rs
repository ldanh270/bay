#![cfg(target_os = "linux")]

use rdocker_images::rootfs::apply_layer;
use std::fs::{self, File};
use std::os::unix::fs::symlink;
use std::path::Path;
use tar::{Builder, Header};

const TAR: &str = "application/vnd.oci.image.layer.v1.tar";

fn layer(path: &Path, files: &[(&str, &[u8])]) {
    let mut output = Builder::new(File::create(path).unwrap());
    for (path, contents) in files {
        let mut header = Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_uid(0);
        header.set_gid(0);
        header.set_cksum();
        output.append_data(&mut header, path, *contents).unwrap();
    }
    output.finish().unwrap();
}

#[test]
fn whiteouts_remove_lower_entries_without_removing_files_from_the_same_layer() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("rootfs");
    fs::create_dir(&root).unwrap();
    let lower = directory.path().join("lower.tar");
    let upper = directory.path().join("upper.tar");
    layer(
        &lower,
        &[
            ("gone", b"old"),
            ("opaque/lower", b"old"),
            ("replace", b"old"),
        ],
    );
    layer(
        &upper,
        &[
            ("opaque/new", b"new"),
            ("opaque/.wh..wh..opq", b""),
            (".wh.gone", b""),
            ("replace", b"new"),
            (".wh.replace", b""),
        ],
    );

    apply_layer(&root, &lower, TAR).unwrap();
    apply_layer(&root, &upper, TAR).unwrap();

    assert!(!root.join("gone").exists());
    assert!(!root.join("opaque/lower").exists());
    assert!(!root.join("opaque/.wh..wh..opq").exists());
    assert_eq!(fs::read(root.join("opaque/new")).unwrap(), b"new");
    assert_eq!(fs::read(root.join("replace")).unwrap(), b"new");
}

#[test]
fn whiteout_cannot_delete_files_through_a_symlink_outside_the_root() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("rootfs");
    let outside = directory.path().join("outside");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"original").unwrap();
    symlink(&outside, root.join("escape")).unwrap();
    let upper = directory.path().join("upper.tar");
    layer(&upper, &[("escape/.wh.keep", b"")]);

    assert_eq!(
        apply_layer(&root, &upper, TAR).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"original");
}
