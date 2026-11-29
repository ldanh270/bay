# Installation

## Windows 10 / 11 (x64)

### Using the Installer (Recommended)

1. Run `bay-setup-x64.exe`.
2. Setup automatically:
   - Enables WSL 2 if needed (Windows may prompt for a reboot on first-time setup).
   - Creates a dedicated WSL 2 distribution named `bay` under `%LOCALAPPDATA%\bay\engine`.
   - Installs rootless dependencies (`uidmap`, `slirp4netns`, `iproute2`, `iptables`, `systemd`)
     and configures `bay.service` to run `bayd` inside a multi-UID rootless user namespace.
   - Installs **Bay Desktop** (`bay-desktop.exe`) and the Windows CLI (`bay.exe`) into
     `%LOCALAPPDATA%\Programs\Bay Desktop` and adds it to your user `PATH`.
3. Open **Bay Desktop** or a new PowerShell window to start using `bay`.

### Uninstalling on Windows

Run **Uninstall** from Windows *Installed apps* (or `uninstall.exe` in
`%LOCALAPPDATA%\Programs\Bay Desktop`). Uninstalling removes the Desktop app,
Windows CLI, and shortcuts while preserving the `bay` WSL 2 distribution so your
images and volumes are not lost unexpectedly. To remove all engine data as well:

```powershell
wsl --unregister bay
```

## Linux (x86_64)

### Prerequisites

Install the runtime dependencies on Debian/Ubuntu:

```bash
sudo apt-get update
sudo apt-get install -y ca-certificates iproute2 iptables slirp4netns uidmap util-linux
```

Install [Youki](https://github.com/youki-dev/youki) (`youki` 0.8.0+) and ensure
your user has subordinate UID/GID ranges configured in `/etc/subuid` and `/etc/subgid`
(for example `youruser:100000:65536`).

### Build from Source

```bash
cargo build --release --locked -p bay -p bayd
```

Start the rootless daemon inside a multi-UID user namespace:

```bash
unshare --user --map-root-user --map-auto -- \
  ./target/release/bayd \
    --socket "${XDG_RUNTIME_DIR:-/run/bay}/bay.sock" \
    --data-root "$HOME/.local/state/bay"
```

Point the CLI to the socket (if not using the default `$XDG_RUNTIME_DIR/bay.sock`):

```bash
export BAY_HOST="unix://${XDG_RUNTIME_DIR:-/run/bay}/bay.sock"
./target/release/bay info
```
