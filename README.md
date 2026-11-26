# rdocker

`rdocker` launches the official Docker CLI, including its Compose and Buildx plugins, against the Rust engine `rdockerd` by default. The engine supports image management and a first Linux container profile for `run`, `ps`, `inspect`, `wait`, `logs`, `start`, `stop`, `restart`, `kill`, and `rm`.

Use `rdocker save -o image.tar repository:tag` to export a Linux image for `docker load`. Pass a repository name to export all its local tags. Image loading in `rdocker` is still planned.

## Development on Linux

Install the Rust toolchain and the Docker CLI. Install the Compose and Buildx plugins for their respective commands. Container execution requires Youki in `PATH` or set via `RDOCKER_YOUKI`, plus a Linux host with user namespaces and the rootless cgroup setup Youki requires. Start `rdockerd` as the intended unprivileged user.

```sh
cargo build --workspace --locked
runtime_dir=$(mktemp -d)
export RDOCKER_HOST="unix://$runtime_dir/rdocker.sock"
target/debug/rdockerd --socket "$runtime_dir/rdocker.sock" --data-root "$runtime_dir/state" &
daemon_pid=$!
while [ ! -S "$runtime_dir/rdocker.sock" ]; do kill -0 "$daemon_pid" || break; sleep 0.1; done
target/debug/rdocker version
target/debug/rdocker info
target/debug/rdocker pull alpine
target/debug/rdocker image inspect alpine
target/debug/rdocker run --rm --network none alpine sh -c 'echo "pid=$$"; exit 7'
```

`RDOCKER_DOCKER_CLI` selects a Docker CLI executable when it is not on `PATH`. By default `rdocker` targets a Unix socket on Linux and `npipe:////./pipe/rdocker_engine` on Windows. The Windows bridge is part of a later phase.

The first runtime profile requires `--network none` and supports foreground and detached containers with a single UID/GID map. `restart` supports containers created without `--rm`. The non-interactive `exec` API passes with the runtime double. Youki 0.8.0 rootless returns `EPERM` while joining the container's PID namespace on the tested WSL 2 setup. Bridge networking, port publishing, volumes, interactive sessions, Compose deployments and image builds are later milestones.

## Compatibility checks

```sh
cargo test --workspace --locked
sh tests/compat/engine-unix.sh
python tests/compat/smoke.py --context default --level build
```

The last command uses a Docker Engine with the fixture Alpine digest already present. It creates a temporary Compose project and builds a tagged fixture image. The test cleans up its project and image.

Set `RDOCKER_TEST_IMAGE` to an image pinned by digest to exercise registry pull, local inspection and image recovery after Engine restart in the Unix integration test. With Python 3, add `RDOCKER_TEST_EXPORT=1` to verify tar metadata, tag selection, and a missing-image error.

`tests/compat/run-unix.sh` checks `run --rm` through Docker CLI, including stdout, stderr, and the process exit code. Set `RDOCKER_TEST_STOP=1` to check stop signals, the timeout saved at container creation, and the CLI timeout override. With Youki, set `RDOCKER_TEST_CONTAINER_RESTART=1` to exercise `restart` and `start` with the same container ID, writable filesystem, and logs. Set `RDOCKER_TEST_RESTART=1` to check detached execution across Engine restart. Add `RDOCKER_TEST_EXEC=1` to exercise non-interactive exec in that test.

Foreground run, stop, container restart, and detached execution across Engine restart passed with Youki 0.8.0 and Docker CLI 29.8.2 as an unprivileged user on Ubuntu 24.04.5 under WSL 2 with a working systemd user manager and cgroup v2. For a runtime double, set `RDOCKER_YOUKI` to the absolute path of an executable copy of `tests/compat/youki-fixture.sh`. Set `RDOCKER_TEST_FIXTURE_FAILURE=1` to exercise the double's startup failure. In an environment where Youki is expected to fail at startup, `RDOCKER_TEST_START_FAILURE=1` checks that Docker CLI receives the runtime error and `--rm` clears the container.

See the [implementation plan](docs/superpowers/plans/2026-11-25-rdocker-engine.md) for the remaining runtime, Compose, build and deployment work.
