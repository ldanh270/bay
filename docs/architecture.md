# Architecture

Bay is organized as a modular Rust workspace plus a native desktop application,
designed to replace the traditional Go-based Docker CLI, Compose plugin, BuildKit,
and daemon stack with a cohesive, rootless Rust implementation.

## Component Overview

| Layer | Crate / App | Role |
| ----- | ----------- | ---- |
| Desktop UI | `desktop` (`bay-desktop`) | Native Windows/Linux GUI built with `eframe`/`egui` + AccessKit |
| CLI | `crates/bay` | Unified CLI (`bay`). On Linux it talks directly to `bayd` over Unix sockets; on Windows it bridges seamlessly into the managed WSL 2 `bay` distribution. |
| Daemon | `crates/bayd` | Rootless Linux daemon serving the HTTP API, container monitors, network gateways, and runtime hooks. |
| Engine API | `crates/engine-api` | Docker-compatible HTTP API (`/containers`, `/images`, `/volumes`, `/networks`, `/build`, `/exec`, `/info`, `/version`, `/_ping`). |
| OCI Runtime Adapter | `crates/runtime` | Generates OCI `config.json` bundles, resolves users/groups from rootfs `/etc/passwd` & `/etc/group`, configures default capabilities, and launches `youki`. |
| Image Store | `crates/images` | OCI/Docker Hub HTTP pull client, SHA-256 content-addressed blob store, and symlink/whiteout-safe layer extractor. |
| Image Builder | `crates/builder` | Native Dockerfile compiler, multi-stage dependency graph, SHA-256 stage cache, `RUN` mounts, `COPY --chown`, and rootless egress via `slirp4netns`. |
| Compose Engine | `crates/compose` | Pure-Rust Compose v2 YAML parser, `.env` interpolator, `extends`/`include` resolver, and canonical normalizer. |
| State Store | `crates/state` | SQLite (WAL mode) persistence for containers, exit sequences, restart state, exec sessions, images, volumes, and network endpoints. |

## Rootless Multi-UID Execution Model

On Linux and WSL 2, `bay.service` launches `bayd` inside a rootless user namespace:

```bash
unshare --user --map-root-user --map-auto -- bayd --socket /run/bay/bay.sock --data-root ~/.local/state/bay
```

1. The host user (e.g., `bay`, UID 1000) maps to UID `0` inside the daemon's user
   namespace, while `/etc/subuid` and `/etc/subgid` map container UIDs/GIDs
   `1..65536` via `newuidmap`/`newgidmap`.
2. Image layers unpacked by `bay-images` preserve real container file ownership
   (e.g., `www-data`, `mysql`, `postgres`, `_apt`).
3. Containers inherit this multi-UID user namespace with isolated `pid`, `mount`,
   `ipc`, `uts`, and `network` namespaces, standard non-privileged OCI capabilities,
   `/dev/pts` mount, and masked `/proc` paths.
4. When `bayd` is launched without subordinate ID maps (for example in minimal CI
   environments), `bay-runtime` automatically falls back to a single-UID rootless
   user namespace.

## Networking & Port Publishing

- Each Compose project or custom bridge network runs a dedicated rootless network
  gateway namespace (`baybr0` bridge, embedded DNS resolver for container aliases,
  and optional `slirp4netns` uplink `baytap0` for outbound internet access).
- Published TCP and UDP ports are relayed between host sockets and the gateway
  namespace over framed Unix domain sockets.
