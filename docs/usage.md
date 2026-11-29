# Usage Guide

## Containers

```bash
# Run a one-off container and remove it on exit
bay run --rm alpine sh -c "uname -a"

# Run detached with a name, restart policy, environment, mounts, and ports
bay run -d \
  --name app \
  --restart=unless-stopped \
  -e APP_ENV=production \
  -v app_data:/data \
  -p 8080:80 \
  nginx:alpine

# Run as a specific user (numeric UID:GID or name from /etc/passwd)
bay run --rm --user 33:33 debian:bookworm-slim id

# Drop Linux capabilities
bay run --rm --cap-drop=NET_RAW alpine sh -c "echo hardened"

# Lifecycle and inspection
bay ps -a
bay logs -f app
bay exec app sh -c "ls -la /data"
bay exec --user www-data app id
bay inspect app
bay stop app
bay start app
bay restart app
bay rm -f app
```

### Supported Restart Policies

- `no` — do not automatically restart (default)
- `always` — always restart on exit until explicitly stopped
- `unless-stopped` — restart on exit unless explicitly stopped via `bay stop` / `bay kill`
- `on-failure[:max_retries]` — restart only when the exit code is non-zero, up to `max_retries` (unlimited if omitted or `0`)

## Images & Builds

```bash
bay pull debian:bookworm-slim
bay images
bay tag debian:bookworm-slim my-debian:local
bay save -o my-debian.tar my-debian:local
bay rmi my-debian:local

# Native Dockerfile build with stage caching and rootless egress
bay build -t myapp:dev .
bay build -f Dockerfile.prod --build-arg VERSION=1.0 --target release --no-cache -t myapp:1.0 .
```

## Networks & Volumes

```bash
bay network create app-net
bay network ls
bay network inspect app-net
bay network rm app-net

bay volume create pg-data
bay volume ls
bay volume inspect pg-data
bay volume rm pg-data
```

## Compose

Bay includes a native pure-Rust Compose v2 parser, normalizer, and orchestrator:

```bash
bay compose up -d
bay compose up -d --build
bay compose ps
bay compose logs -f
bay compose config --format json
bay compose stop
bay compose start
bay compose restart
bay compose down
bay compose down -v
```

Supported Compose features include multi-file `-f` overrides, `.env` and `--env-file`
interpolation, `include`, `extends`, `profiles`, `build`, `depends_on`, `healthcheck`,
`restart`, `ports` (TCP & UDP), `volumes` (bind & named), `configs`, `secrets`,
and isolated per-project bridge networks with built-in DNS service discovery.

## Environment Variables

| Variable | Description |
| -------- | ----------- |
| `BAY_HOST` | Daemon Unix socket URI (default: `unix://$XDG_RUNTIME_DIR/bay.sock` or `unix:///run/bay/bay.sock`) |
| `BAY_YOUKI` | Path to the `youki` OCI runtime binary |
| `BAY_SLIRP4NETNS` | Path to `slirp4netns` for rootless outbound container and build networking |
| `BAY_WSL_DISTRO` | Override the target WSL 2 distribution used by `bay.exe` on Windows |
| `BAY_WSL_USER` | Override the Linux user inside the WSL 2 distribution |
