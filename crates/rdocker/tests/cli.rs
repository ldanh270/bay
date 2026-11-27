use std::process::Command;

#[test]
fn local_version_does_not_require_docker() {
    let result = Command::new(env!("CARGO_BIN_EXE_rdocker"))
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .arg("--version")
        .output()
        .unwrap();

    assert!(result.status.success());
    assert_eq!(
        String::from_utf8(result.stdout).unwrap().trim(),
        concat!("rdocker ", env!("CARGO_PKG_VERSION"))
    );
}

#[cfg(windows)]
#[test]
fn local_help_does_not_require_wsl_or_docker() {
    let result = Command::new(env!("CARGO_BIN_EXE_rdocker"))
        .env("SystemRoot", "missing-rdocker-windows-fixture")
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .arg("--help")
        .output()
        .unwrap();

    assert!(result.status.success());
    let help = String::from_utf8_lossy(&result.stdout);
    assert!(help.contains("Usage: rdocker"));
    assert!(help.contains("--wsl-status"));
}

#[test]
fn external_client_failure_gets_reported() {
    let result = Command::new(env!("CARGO_BIN_EXE_rdocker"))
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .args(["compose", "up", "--build", "--detach"])
        .output()
        .unwrap();

    assert_eq!(result.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&result.stderr).contains("RDOCKER_DOCKER_CLI"));
}
