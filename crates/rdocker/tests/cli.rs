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
        .env("RDOCKER_NATIVE_COMPOSE", "1")
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .args(["compose", "-p", "config", "up", "--build", "--detach"])
        .output()
        .unwrap();

    assert_eq!(result.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&result.stderr).contains("RDOCKER_DOCKER_CLI"));
}

#[test]
fn compose_config_resolves_local_include_without_docker_or_wsl() {
    let fixtures =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/compat/compose");
    let result = Command::new(env!("CARGO_BIN_EXE_rdocker"))
        .env("RDOCKER_NATIVE_COMPOSE", "1")
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .env("RDOCKER_FIXTURE_EMPTY", "")
        .current_dir(&fixtures)
        .args([
            "compose",
            "-p",
            "native-demo",
            "-f",
            "config.yaml",
            "--profile",
            "tools",
            "config",
            "--format",
            "json",
        ])
        .output()
        .unwrap();

    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let output = String::from_utf8(result.stdout).unwrap();
    assert!(output.contains("\"name\": \"native-demo\""));
    assert!(output.contains("\"tool\""));
    assert!(output.contains("\"EMPTY\": \"\""));
    assert!(output.contains("\"DEFAULTED\": \"fallback\""));
    assert!(output.contains("\"DOLLAR\": \"$$VALUE\""));
}
