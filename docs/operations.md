# Operations Guide

## Windows Managed WSL 2 Engine

The Windows installer provisions a dedicated WSL 2 distribution named `bay`
running systemd and the rootless `bay.service` user unit.

### Checking Engine Health

```powershell
bay --wsl-status
bay info
```

Inspect the systemd service and logs inside WSL 2:

```powershell
wsl -d bay -u bay -- systemctl --user status bay.service
wsl -d bay -u root -- journalctl --no-pager -n 50 _SYSTEMD_USER_UNIT=bay.service
```

### Restarting the Engine

```powershell
wsl -d bay -u bay -- systemctl --user restart bay.service
```

Or restart the entire WSL 2 distribution:

```powershell
wsl --terminate bay
bay info
```

### Upgrading

Run the newer `bay-setup-x64.exe`. Setup upgrades the Windows Desktop app, CLI,
Linux `bayd`/`bay` binaries, and systemd configuration in place while preserving
existing images, containers, and volumes stored under `~/.local/state/bay`.

### Backing Up or Resetting Engine Data

Export the WSL 2 distribution before major changes:

```powershell
wsl --export bay bay-backup.tar
```

To completely remove the distribution and all stored container/image data:

```powershell
wsl --unregister bay
```

## Troubleshooting

### `bay` command not found after installation
Open a new terminal window (or launch **Bay PowerShell** from the Start menu) so
the updated user `PATH` takes effect. Verify with:

```powershell
Get-Command bay
```

### Outbound network access inside `bay build` or containers
Ensure `slirp4netns` is installed and `BAY_SLIRP4NETNS=/usr/bin/slirp4netns` is
set in `bay.service` (configured automatically by the Windows installer).

### Multi-UID / `chown` / `apt-get` errors on Linux
Verify that `uidmap` (`newuidmap`/`newgidmap`) is installed and `/etc/subuid` and
`/etc/subgid` contain a subordinate range for the user running `bayd`:

```bash
grep "^$(whoami):" /etc/subuid /etc/subgid
```
