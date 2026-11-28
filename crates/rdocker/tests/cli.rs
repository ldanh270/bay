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

#[cfg(unix)]
#[test]
fn default_client_connects_to_the_rust_engine_instead_of_launching_docker() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("engine.sock");
    let result = Command::new(env!("CARGO_BIN_EXE_rdocker"))
        .env_remove("RDOCKER_NATIVE_ENGINE")
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .env("RDOCKER_HOST", format!("unix://{}", socket.display()))
        .arg("version")
        .output()
        .unwrap();

    let error = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(1), "{error}");
    assert!(error.contains(socket.to_str().unwrap()), "{error}");
}

#[cfg(unix)]
#[test]
fn native_mode_does_not_fall_back_to_docker_for_unimplemented_commands() {
    let result = Command::new(env!("CARGO_BIN_EXE_rdocker"))
        .env("RDOCKER_NATIVE_ENGINE", "1")
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .env(
            "RDOCKER_HOST",
            "unix:///missing-rdocker-engine-fixture.sock",
        )
        .args(["unimplemented-command"])
        .output()
        .unwrap();

    assert_eq!(result.status.code(), Some(1));
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("unsupported native command: unimplemented-command"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn native_version_reports_the_configured_socket_when_engine_is_unavailable() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("engine.sock");
    let result = Command::new(env!("CARGO_BIN_EXE_rdocker"))
        .env("RDOCKER_NATIVE_ENGINE", "1")
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .env("RDOCKER_HOST", format!("unix://{}", socket.display()))
        .arg("version")
        .output()
        .unwrap();

    assert_eq!(result.status.code(), Some(1));
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains(socket.to_str().unwrap()), "{error}");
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

#[test]
fn native_engine_reads_compose_config_without_a_daemon() {
    let result = Command::new(env!("CARGO_BIN_EXE_rdocker"))
        .env("RDOCKER_NATIVE_ENGINE", "1")
        .env_remove("RDOCKER_NATIVE_COMPOSE")
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .current_dir(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/compat/compose"),
        )
        .args(["compose", "-f", "config.yaml", "config", "--services"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        String::from_utf8_lossy(&result.stdout)
            .lines()
            .any(|line| line == "primary")
    );
}

#[cfg(unix)]
#[test]
fn native_compose_sends_build_to_the_engine_socket() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("compose.yaml"),
        "services:\n  worker:\n    build: .\n    network_mode: none\n",
    )
    .unwrap();
    std::fs::write(directory.path().join("Dockerfile"), "FROM scratch\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_rdocker"))
        .env("RDOCKER_NATIVE_ENGINE", "1")
        .env("RDOCKER_DOCKER_CLI", "missing-rdocker-client-fixture")
        .env(
            "RDOCKER_HOST",
            "unix:///missing-rdocker-engine-fixture.sock",
        )
        .current_dir(directory.path())
        .args(["compose", "up", "-d", "--build"])
        .output()
        .unwrap();

    assert_eq!(result.status.code(), Some(1));
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("/missing-rdocker-engine-fixture.sock"),
        "{error}"
    );
}
