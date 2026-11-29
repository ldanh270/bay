# Development Guide

## Building and Testing

### Windows Host

```powershell
# Formatting check
cargo fmt --all -- --check

# Workspace unit and protocol tests
cargo test --workspace --locked

# Bay Desktop tests and lints
cargo test --manifest-path desktop/Cargo.toml --locked
cargo clippy --manifest-path desktop/Cargo.toml --locked --all-targets -- -D warnings
```

### Linux / WSL 2

```bash
cargo fmt --all -- --check
cargo test --workspace --locked
```

### End-to-End Compatibility Scripts (Linux / WSL 2)

The `tests/compat/` directory contains shell suites that launch `bayd` against a
real `youki` binary and verify:

- `engine-unix.sh` — engine API, image pull/tag/save/rmi, volumes
- `run-unix.sh` — container run, bind mounts, named volumes, stop, restart, exec
- `compose-unix.sh` & `native-compose-unix.sh` — Compose config & lifecycle
- `native-build-unix.sh` — Dockerfile builds, caching, `RUN --mount`
- `native-compose-stack-unix.sh` — multi-service stacks with healthchecks and DNS
- `network-unix.sh` — bridge networking, DNS, TCP and UDP port publishing

## Building the Windows Installer

The installer bundles:
- `bay-desktop.exe` (Windows release)
- `bay.exe` (Windows release)
- `bay` and `bayd` (Linux `x86_64-unknown-linux-gnu` release, built inside WSL)
- `youki` 0.8.0 (static musl release, verified by SHA-256)

Build command:

```powershell
.\packaging\windows\Build-Setup.ps1 `
  -BuildDistribution <wsl-build-distro> `
  -BuildUser <wsl-user> `
  -LinuxCargo <path-to-cargo-in-wsl>
```

Output: `target/setup/bay-setup-x64.exe` (or `bay-setup-qa-x64.exe` with `-Qa`).

To run the automated installer QA harness:

```powershell
.\packaging\windows\Test-Setup.ps1
```
