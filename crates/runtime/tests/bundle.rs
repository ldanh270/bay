use rdocker_runtime::{
    Process,
    bundle::{
        DEFAULT_CAPABILITIES, SecurityOptions, UserNamespace, write_rootless,
        write_rootless_configured,
    },
};
use serde_json::Value;
use std::fs;

fn process() -> Process {
    Process {
        args: vec!["/bin/sh".into(), "-c".into(), "exit 7".into()],
        env: vec!["GREETING=test".into()],
        cwd: "/".into(),
        user: "0:0".into(),
    }
}

#[test]
fn rootless_bundle_preserves_the_command_and_isolates_namespaces() {
    let bundle = tempfile::tempdir().unwrap();
    fs::create_dir(bundle.path().join("rootfs")).unwrap();
    write_rootless(bundle.path(), &process(), 1000, 1001, true).unwrap();

    let config: Value =
        serde_json::from_slice(&fs::read(bundle.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(
        config["process"]["args"],
        serde_json::json!(["/bin/sh", "-c", "exit 7"])
    );
    assert_eq!(config["process"]["noNewPrivileges"], false);
    assert_eq!(
        config["process"]["capabilities"]["effective"],
        serde_json::json!(DEFAULT_CAPABILITIES)
    );
    assert_eq!(config["root"]["path"], "rootfs");
    assert_eq!(config["root"]["readonly"], true);
    assert_eq!(config["linux"]["uidMappings"][0]["hostID"], 1000);
    assert_eq!(config["linux"]["gidMappings"][0]["hostID"], 1001);
    let namespaces = config["linux"]["namespaces"].as_array().unwrap();
    for kind in ["user", "pid", "network", "mount"] {
        assert!(namespaces.iter().any(|entry| entry["type"] == kind));
    }
}

#[test]
fn single_uid_mapping_rejects_an_unmapped_user() {
    let bundle = tempfile::tempdir().unwrap();
    fs::create_dir(bundle.path().join("rootfs")).unwrap();
    let mut process = process();
    process.user = "1001".into();

    assert_eq!(
        write_rootless(bundle.path(), &process, 1000, 1001, false)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidInput
    );
    assert!(!bundle.path().join("config.json").exists());
}

#[test]
fn inherited_multi_uid_resolves_named_user_and_applies_cap_drop() {
    let bundle = tempfile::tempdir().unwrap();
    let etc = bundle.path().join("rootfs/etc");
    fs::create_dir_all(&etc).unwrap();
    fs::write(
        etc.join("passwd"),
        "root:x:0:0:root:/root:/bin/sh\nmysql:x:999:998:MySQL:/nonexistent:/bin/false\n",
    )
    .unwrap();
    fs::write(etc.join("group"), "root:x:0:\nmysql:x:998:\n").unwrap();
    let mut proc = process();
    proc.user = "mysql".into();

    write_rootless_configured(
        bundle.path(),
        &proc,
        UserNamespace::Inherited {
            max_uid: 65536,
            max_gid: 65536,
        },
        false,
        &[],
        None,
        &SecurityOptions {
            cap_drop: vec!["NET_RAW".into()],
            no_new_privileges: true,
        },
    )
    .unwrap();

    let config: Value =
        serde_json::from_slice(&fs::read(bundle.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(config["process"]["user"]["uid"], 999);
    assert_eq!(config["process"]["user"]["gid"], 998);
    assert_eq!(config["process"]["noNewPrivileges"], true);
    assert_eq!(
        config["process"]["capabilities"]["effective"],
        serde_json::json!([])
    );
    let bounding = config["process"]["capabilities"]["bounding"]
        .as_array()
        .unwrap();
    assert!(!bounding.iter().any(|cap| cap == "CAP_NET_RAW"));
    assert!(bounding.iter().any(|cap| cap == "CAP_NET_BIND_SERVICE"));
    let namespaces = config["linux"]["namespaces"].as_array().unwrap();
    assert!(!namespaces.iter().any(|entry| entry["type"] == "user"));
    assert!(config["linux"].get("uidMappings").is_none());
}
