# Project Structure

This document provides a complete reference for the Bay repository layout,
explaining the role of every top-level directory, Rust crate, and major module.

## Top-Level Layout

```text
.
├── crates/          # Core Rust workspace (CLI, daemon, API, runtime, images, builder, compose, state)
├── desktop/         # Standalone native GUI application (Bay Desktop, eframe/egui)
├── packaging/       # Windows NSIS installer scripts and WSL 2 engine provisioning
├── tests/           # End-to-end compatibility suites and benchmarks
├── docs/            # User, operations, architecture, and developer documentation
├── .github/         # GitHub issue and pull request templates
├── Cargo.toml       # Core Rust workspace manifest
├── Cargo.lock       # Locked dependency versions for the core workspace
└── README.md        # Project overview and quickstart
```

## Request Flow Overview

1. Users interact via the **`bay` CLI** (`crates/bay`) or **Bay Desktop** (`desktop/`).
2. On Windows, commands are bridged seamlessly into the managed WSL 2 `bay`
   distribution; on Linux, the CLI talks directly to `bayd` over a Unix socket.
3. **`bayd`** (`crates/bayd`) hosts the Docker-compatible HTTP API
   (`crates/engine-api`) and coordinates image pulls (`crates/images`),
   Dockerfile builds (`crates/builder`), Compose parsing (`crates/compose`),
   SQLite state persistence (`crates/state`), and container execution via
   `youki` (`crates/runtime`).

## Core Workspace (`crates/`)

Declared in the root [`Cargo.toml`](../Cargo.toml), the core workspace is split
into eight focused crates:

### `crates/bay` — Unified CLI (`bay`)

- `src/main.rs` — CLI entry point and subcommand dispatch (`run`, `ps`, `build`, `compose`, `logs`, `exec`, `images`, `network`, `volume`, etc.).
- `src/windows.rs` — Windows-to-WSL 2 command and path bridging.
- `src/native_engine.rs` & `src/native_engine/` — Native Linux engine client:
  - `client.rs` — HTTP-over-Unix-socket client talking to `bayd`.
  - `commands.rs` — Container, image, volume, and network CLI handlers.
  - `build.rs` — Image build context streaming and progress output.
  - `compose.rs`, `compose/attach.rs`, `compose/resources.rs` — Compose orchestration, log/stream attachment, and resource lifecycle.
- `src/native_compose.rs` — Compose command integration.
- `tests/cli.rs` — CLI integration tests.

### `crates/bayd` — Rootless Linux Daemon (`bayd`)

- `src/main.rs` — Daemon entry point and CLI flags (`--socket`, `--data-root`, etc.).
- `src/linux.rs` — Rootless Linux daemon runtime, container monitoring, signal handling, and network gateway lifecycle.

### `crates/engine-api` — Docker-Compatible HTTP API

- `src/lib.rs` — HTTP router exposing Docker-compatible endpoints (`/containers`, `/images`, `/volumes`, `/networks`, `/build`, `/exec`, `/info`, `/version`, `/_ping`).
- `src/containers/` — Container lifecycle and networking:
  - `mod.rs` & `runtime.rs` — Create, start, stop, restart policies, and removal.
  - `exec.rs` — Interactive and non-interactive `exec` sessions.
  - `stream.rs` — Multiplexed `stdout`/`stderr` log streaming and attach.
  - `health.rs` — Container healthcheck runner and status tracking.
  - `mounts.rs` — Bind mounts and named volume resolution.
  - `filters.rs` & `names.rs` — Listing filters and container name handling.
  - `networks.rs`, `networks/gateway.rs`, `networks/gateway/egress.rs` — Bridge networks (`baybr0`), embedded DNS aliases, TCP/UDP port relay, and `slirp4netns` outbound egress.
- `src/images.rs` & `src/images/export.rs` — Image pull, inspect, tag, remove, and export/save endpoints.
- `src/build.rs` — Build endpoint wiring `bay-builder`.
- `src/volumes.rs` — Volume CRUD endpoints.
- `tests/protocol.rs` & `tests/build.rs` — API protocol and build tests.

### `crates/runtime` — OCI Runtime Adapter (`youki`)

- `src/lib.rs` — Process execution and lifecycle adapter around the `youki` OCI runtime.
- `src/bundle.rs` — Generates OCI `config.json`, configures multi-UID/single-UID rootless user namespaces, resolves users/groups from rootfs `/etc/passwd` and `/etc/group`, and sets default capabilities and masked `/proc` paths.
- `src/network.rs` — Container network namespace setup.
- `tests/bundle.rs` & `tests/process.rs` — OCI bundle generation and process tests.

### `crates/images` — OCI Image Store & Registry Client

- `src/lib.rs` — SHA-256 content-addressed blob and manifest store.
- `src/registry.rs` — HTTP client for pulling images from Docker Hub and OCI registries.
- `src/rootfs.rs` — Symlink-safe and whiteout-safe layer unpacking preserving container UID/GID ownership.
- `src/archive.rs` — Tar archive packing and unpacking helpers.
- `tests/` — Unit and integration tests (`content_store.rs`, `registry.rs`, `rootfs.rs`).

### `crates/builder` — Native Dockerfile Builder

- `src/lib.rs` — Public build entry points and orchestration.
- `src/frontend.rs` — Dockerfile parser and instruction frontend.
- `src/solve.rs` — Multi-stage dependency graph solver and SHA-256 stage caching.
- `src/filesystem.rs` — Layer diffing, `COPY --chown`, and filesystem operations.
- `src/mounts.rs` — `RUN --mount` handling (bind, cache, tmpfs, secret).
- `src/network.rs` — Rootless `slirp4netns` egress during build steps.
- `src/image.rs` — Final OCI image assembly and commit to `bay-images`.

### `crates/compose` — Compose v2 Engine

- `src/lib.rs` — Public Compose model and API.
- `src/yaml.rs` & `src/load.rs` — Compose v2 YAML parsing with `extends` and `include` resolution.
- `src/interpolate.rs` — `.env` loading and variable interpolation.
- `src/normalize.rs` — Canonical normalization of services, networks, volumes, and ports.

### `crates/state` — SQLite State Store

- `src/lib.rs` — SQLite (WAL mode) schema and persistence for containers, exit sequences, restart state, exec sessions, and images.
- `src/networks.rs` — Network and endpoint persistence.
- `src/volumes.rs` — Named volume persistence.
- `tests/` — State persistence tests (`images.rs`, `reservations.rs`).

## Native Desktop Application (`desktop/`)

Maintained as its own Cargo workspace (`desktop/Cargo.toml`) built with
`eframe` / `egui` and AccessKit:

- `src/main.rs` & `src/app.rs` — Application bootstrap, state, and main UI loop.
- `src/engine.rs`, `src/cli.rs`, `src/compose.rs`, `src/process.rs` — Backend integration layer invoking `bay` and managing background tasks.
- `src/view.rs` & `src/view/` — UI screens and shared components:
  - `chrome.rs` — Window layout, navigation sidebar, and status chrome.
  - `theme.rs` — Color palette and styling tokens.
  - `dialogs.rs` — Confirmation and modal dialogs.
  - `containers.rs` — Container list, inspect, logs, and controls.
  - `images.rs` — Local image management view.
  - `compose.rs` — Compose projects and stack controls.
  - `resources.rs` — Volumes and networks overview.
  - `connection.rs` — Engine connection diagnostics and setup state.

## Packaging (`packaging/windows/`)

Scripts and templates for building `bay-setup-x64.exe` and provisioning the
managed WSL 2 `bay` distribution:

- **Build & QA:** `Build-Setup.ps1`, `build-linux.sh`, `bay.nsi` (NSIS installer script), `Test-Setup.ps1`.
- **Host Installation:** `Install-Engine.ps1`, `Update-UserPath.ps1`, `Open-Bay-PowerShell.cmd`.
- **WSL 2 Engine Config:** `bay.service` (systemd unit for `bayd`), `configure-engine.sh`, `start-engine.sh`, `managed-client.sh`, `bay-dbus.conf`, `bay-runtime.conf`, `bay-user.conf`.

## Tests (`tests/`)

- `tests/compat/` — End-to-end compatibility shell scripts and Python smoke tests (`run-unix.sh`, `engine-unix.sh`, `network-unix.sh`, `native-build-unix.sh`, `compose-unix.sh`, `native-compose-unix.sh`, `native-compose-stack-unix.sh`, `smoke.py`, `youki-fixture.sh`), plus Compose test fixtures in `tests/compat/compose/`.
- `tests/bench/` — Benchmark runner (`run.py`).

## Documentation & Governance

- `docs/` — [Getting Started](getting-started.md), [Installation](installation.md), [Usage Guide](usage.md), [Architecture](architecture.md), [Project Structure](project-structure.md), [Operations](operations.md), and [Development Guide](development.md).
- `.github/` — Issue templates (`ISSUE_TEMPLATE/`) and pull request template (`PULL_REQUEST_TEMPLATE.md`).
- Root governance & config files — `LICENSE`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `ACCESSIBILITY.md`, `.gitignore`, `.gitattributes`.
