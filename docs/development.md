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

## Building the Windows Installer (Production Release)

`packaging/windows/Build-Setup.ps1` compiles all Windows and Linux release
binaries (`--release --locked`, with `lto = "thin"` and `strip = true`) and
packages them into a single Windows installer (`bay-setup-x64.exe`).

### What the Installer Bundles

- `bay-desktop.exe` — Windows x64 release GUI (`desktop/target/release/bay-desktop.exe`)
- `bay.exe` — Windows x64 release CLI (`target/setup-windows/release/bay.exe`)
- `bay` and `bayd` — Linux `x86_64-unknown-linux-gnu` release binaries (built inside WSL 2)
- `youki` 0.8.0 — static musl OCI runtime (downloaded and SHA-256 verified automatically)

### Prerequisites

- **Windows x64 Rust toolchain** (`x86_64-pc-windows-msvc` or `x86_64-pc-windows-gnu`).
- **A WSL 2 Linux distribution** with Rust (`cargo`) installed to compile the Linux binaries.
- **Internet access** on the first build to automatically download NSIS 3.11 and Youki 0.8.0 into `target/setup-tools/` (both are SHA-256 verified; you do not need to install NSIS manually).

### Step-by-Step Production Build

1. **Run pre-release checks** from the repository root in PowerShell:

   ```powershell
   cargo fmt --all -- --check
   cargo test --workspace --locked
   cargo test --manifest-path desktop/Cargo.toml --locked
   cargo clippy --manifest-path desktop/Cargo.toml --locked --all-targets -- -D warnings
   ```

2. **Find your WSL 2 build distro and `cargo` path** (if you don't know them):

   ```powershell
   wsl -l -q                                          # Lists installed WSL distros
   wsl -d <wsl-build-distro> -- whoami                # Prints your WSL username
   wsl -d <wsl-build-distro> -- bash -lc "which cargo" # Usually /home/<user>/.cargo/bin/cargo
   ```

3. **Build the production installer** (omit `-Qa` for production):

   ```powershell
   .\packaging\windows\Build-Setup.ps1 `
     -BuildDistribution <wsl-build-distro> `
     -BuildUser <wsl-user> `
     -LinuxCargo <path-to-cargo-in-wsl>
   ```

   **Parameters:**
   - `-BuildDistribution` *(required)*: Name of the WSL 2 distribution (e.g., `Ubuntu-24.04`).
   - `-BuildUser` *(optional)*: WSL user to run the Linux build as (defaults to the distro's default user).
   - `-LinuxCargo` *(optional, default `cargo`)*: Full path to `cargo` inside WSL if it is not on the non-interactive `PATH`.
   - `-YoukiArchive` *(optional)*: Local path to a pre-downloaded `youki-0.8.0-x86_64-musl.tar.gz`.
   - `-Offline` *(optional)*: Build without network access using cached crates, NSIS, and Youki in `target/setup-tools/`.
   - `-Qa` *(optional)*: Build a QA installer (`bay-setup-qa-x64.exe`) instead of the production installer.

4. **Locate the output:**
   - Production installer: `target/setup/bay-setup-x64.exe`
   - QA installer (when `-Qa` is passed): `target/setup/bay-setup-qa-x64.exe`

5. **Verify the installer (optional):**

   ```powershell
   .\packaging\windows\Test-Setup.ps1
   ```

### Building Standalone Windows Binaries (Without Packaging)

If you only need the standalone Windows `.exe` files without building the full
NSIS installer:

```powershell
# CLI -> target/release/bay.exe
cargo build --release --locked -p bay

# Bay Desktop GUI -> desktop/target/release/bay-desktop.exe
cargo build --release --locked --manifest-path desktop/Cargo.toml
```
