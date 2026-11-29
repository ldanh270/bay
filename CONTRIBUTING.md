# Contributing to Bay

Thank you for your interest in contributing to **Bay**! We welcome bug reports,
documentation improvements, compatibility fixes, and feature pull requests.

Please read our [Code of Conduct](CODE_OF_CONDUCT.md) before participating.

## Development Prerequisites

Bay is built in Rust (2024 edition) with two targets:

- **Linux (or WSL 2 on Windows)** for `bayd`, `bay` (Linux CLI), `bay-engine-api`,
  `bay-runtime`, `bay-images`, `bay-builder`, `bay-compose`, and `bay-state`.
- **Windows x64** for `bay.exe` (Windows CLI launcher), `bay-desktop.exe`
  (native egui desktop application), and the NSIS installer (`bay-setup-x64.exe`).

Required tools:

- Rust toolchain (`rustup`, `cargo`, `rustfmt`, `clippy`)
- On Linux / WSL 2: `youki` (OCI runtime), `uidmap` (`newuidmap`/`newgidmap`),
  `slirp4netns`, `iproute2`, `iptables`, `util-linux` (`unshare`/`nsenter`)
- On Windows (for packaging): WSL 2 and PowerShell 5.1+ / 7+

## Repository Layout

```text
crates/
  bay/           # CLI binary (Linux engine client + Windows WSL bridge)
  bayd/          # Rootless Linux container daemon
  bay-engine-api/# Docker-compatible HTTP API, container lifecycle, networking
  bay-runtime/   # OCI bundle generation, multi-UID userns, capabilities
  bay-images/    # OCI registry pull, content-addressed blob store, rootfs unpack
  bay-builder/   # Native Dockerfile parser, stage cache, RUN executor
  bay-compose/   # Compose v2 YAML parser, interpolation, normalization
  bay-state/     # SQLite-backed state store for containers, images, volumes, networks
desktop/         # Native Bay Desktop GUI application (eframe / egui)
packaging/       # Windows NSIS installer and managed WSL 2 engine scripts
tests/           # Compatibility suites and benchmarks
docs/            # Architecture, installation, usage, and operations guides
```

## Running Tests

### Windows

```powershell
cargo fmt --all -- --check
cargo test --workspace --locked
cargo test --manifest-path desktop/Cargo.toml --locked
cargo clippy --manifest-path desktop/Cargo.toml --locked --all-targets -- -D warnings
```

### Linux / WSL 2

```bash
cargo fmt --all -- --check
cargo test --workspace --locked
```

### Compatibility Scripts (Linux / WSL 2)

Integration tests live under `tests/compat/` and verify real container execution,
rootless networking, Compose stacks, and native image builds against `bayd` and `youki`.
See [docs/development.md](docs/development.md) for detailed instructions.

## Commit & Pull Request Guidelines

- Follow [Conventional Commits](https://www.conventionalcommits.org/)
  (e.g., `feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `chore:`).
- Keep pull requests focused on a single logical change.
- Add or update unit/integration tests for any behavior change.
- Ensure `cargo fmt --all -- --check` and all relevant Windows and Linux tests pass
  before requesting review.
- Do not include generated build artifacts or temporary files in commits.
