# Bay

**Bay** is a fast, rootless, 100% pure-Rust container engine, Compose runner,
OCI image builder, and native desktop application — built from the ground up with
zero Docker or Go runtime dependencies.

## Highlights

- **100% Pure Rust Core:** CLI (`bay`), daemon (`bayd`), Docker-compatible HTTP
  engine API (`bay-engine-api`), OCI image store (`bay-images`), native Dockerfile
  builder (`bay-builder`), Compose v2 engine (`bay-compose`), SQLite state store
  (`bay-state`), and native GUI (`Bay Desktop`).
- **Rootless Multi-UID/GID Execution:** Runs unprivileged via Linux user
  namespaces (`subuid`/`subgid` with `newuidmap`/`newgidmap`) and the
  [Youki](https://github.com/youki-dev/youki) OCI runtime, supporting real-world
  multi-user images (`mysql`, `postgres`, `php-apache`, `nginx`, Debian/Ubuntu
  `apt-get`/`dpkg`).
- **Docker-Compatible Workflows:** Drop-in CLI and Compose experience (`bay run`,
  `bay build`, `bay compose up -d`, `bay exec`, `bay logs`, `bay ps`, `bay images`,
  `bay network`, `bay volume`) with restart policies (`no`, `always`,
  `unless-stopped`, `on-failure[:N]`), TCP/UDP port publishing, healthchecks, and
  rootless egress via `slirp4netns`.
- **Native Windows + WSL 2 Experience:** Ships a lightweight Windows installer
  (`bay-setup-x64.exe`) that provisions an isolated, self-managed WSL 2 engine
  (`bay`) alongside a fast native `egui` desktop app (**Bay Desktop**).

## Architecture

```text
Windows Host                          Linux / WSL 2 (`bay` distro)
┌────────────────────┐                ┌──────────────────────────────────────────┐
│  Bay Desktop (GUI) │──┐             │  bayd (unshare --user --map-auto)        │
├────────────────────┤  ├── wsl.exe ─▶│   ├── bay-engine-api (HTTP over Unix)    │
│  bay.exe (CLI)     │──┘             │   ├── bay-builder (Dockerfile + cache)   │
└────────────────────┘                │   ├── bay-images (OCI pull + unpack)     │
                                      │   ├── bay-runtime ──▶ Youki (OCI)        │
                                      │   └── bay-state (SQLite WAL)             │
                                      └──────────────────────────────────────────┘
```

### Workspace Crates

| Crate | Responsibility |
| ----- | -------------- |
| [`crates/bay`](crates/bay) | Unified CLI (`bay`) for Linux and Windows WSL bridging |
| [`crates/bayd`](crates/bayd) | Rootless Linux daemon, container monitor, and network gateway |
| [`crates/engine-api`](crates/engine-api) | Docker-compatible HTTP API, container lifecycle, restart policies, TCP/UDP port relay |
| [`crates/runtime`](crates/runtime) | OCI `config.json` generation, multi-UID userns, `/etc/passwd` resolution, default capabilities |
| [`crates/images`](crates/images) | OCI/Docker Hub registry client, content-addressed blob store, whiteout-safe layer unpacking |
| [`crates/builder`](crates/builder) | Native Dockerfile frontend, stage caching, `COPY --chown`, `RUN` mounts & `slirp4netns` egress |
| [`crates/compose`](crates/compose) | Compose v2 YAML loader, variable interpolation, normalization, `extends` & `include` |
| [`crates/state`](crates/state) | SQLite state persistence for containers, exits, images, volumes, and networks |
| [`desktop`](desktop) | Native **Bay Desktop** GUI built with `eframe` / `egui` |

For a complete breakdown of every directory and module in the repository, see the
[Project Structure](docs/project-structure.md) reference.

## Quickstart

### Windows

1. Download or build `bay-setup-x64.exe` and run the installer.
2. Open **Bay Desktop** or a new PowerShell window and verify:

```powershell
bay --version
bay info
```

### Run a Container

```bash
bay run --rm alpine echo "hello from bay"
bay run -d --name web --restart=unless-stopped -p 8080:80 nginx:alpine
bay ps
bay logs web
bay stop web && bay rm web
```

### Build an Image

```bash
bay build -t myapp:latest .
```

### Run a Compose Stack

```bash
bay compose up -d --build
bay compose ps
bay compose logs -f
bay compose down
```

## Building from Source

```powershell
# Format & test Windows workspace + Bay Desktop
cargo fmt --all -- --check
cargo test --workspace --locked
cargo test --manifest-path desktop/Cargo.toml --locked

# Build Windows installer (requires a WSL 2 build distro with Rust)
.\packaging\windows\Build-Setup.ps1 -BuildDistribution <distro> -BuildUser <user>
```

## Documentation

- [Getting Started](docs/getting-started.md)
- [Installation](docs/installation.md)
- [Usage Guide](docs/usage.md)
- [Architecture](docs/architecture.md)
- [Project Structure](docs/project-structure.md)
- [Operations](docs/operations.md)
- [Development Guide](docs/development.md)

## Community & Governance

- [Contributing Guide](CONTRIBUTING.md)
- [Code of Conduct](CODE_OF_CONDUCT.md)
- [Security Policy](SECURITY.md)
- [Accessibility Statement](ACCESSIBILITY.md)

## License

Bay is licensed under the [MIT License](LICENSE).
