use rdocker_runtime::{Process, ProcessOptions};

fn image() -> ProcessOptions {
    ProcessOptions {
        entrypoint: Some(vec!["/bin/app".into()]),
        cmd: Some(vec!["serve".into()]),
        env: Some(vec!["PORT=8080".into(), "LANG=C".into()]),
        working_dir: Some("/app".into()),
        user: Some("1001:1001".into()),
    }
}

#[test]
fn command_and_env_override_image_defaults_without_discarding_entrypoint() {
    let request = ProcessOptions {
        cmd: Some(vec!["help".into()]),
        env: Some(vec!["PORT=9090".into(), "LANG".into(), "DEBUG=1".into()]),
        ..ProcessOptions::default()
    };

    let process = Process::resolve(image(), request).unwrap();
    assert_eq!(process.args, ["/bin/app", "help"]);
    assert_eq!(process.env, ["PORT=9090", "DEBUG=1"]);
    assert_eq!(process.cwd, "/app");
    assert_eq!(process.user, "1001:1001");
}

#[test]
fn explicit_entrypoint_replaces_default_command() {
    let request = ProcessOptions {
        entrypoint: Some(vec!["/bin/true".into()]),
        ..ProcessOptions::default()
    };
    assert_eq!(
        Process::resolve(image(), request).unwrap().args,
        ["/bin/true"]
    );
}

#[test]
fn cleared_entrypoint_uses_explicit_command() {
    let request = ProcessOptions {
        entrypoint: Some(vec![String::new()]),
        cmd: Some(vec!["/bin/sh".into(), "-c".into(), "exit 7".into()]),
        ..ProcessOptions::default()
    };
    assert_eq!(
        Process::resolve(image(), request).unwrap().args,
        ["/bin/sh", "-c", "exit 7"]
    );
}
