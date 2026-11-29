# Security Policy

## Supported Versions

Bay is currently in active `0.x` development. Security fixes are applied to the
latest commit on the `main` branch and the most recent release build.

| Version | Supported |
| ------- | --------- |
| `main` (`0.1.x`) | Yes |
| Older snapshots | No |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

Instead, please report them privately using GitHub's
[Private Vulnerability Reporting](https://github.com/ldanh270/rdocker/security/advisories/new)
feature on this repository.

Please include as much of the following information as possible:

- Description of the vulnerability and its potential impact
- Steps to reproduce or a minimal proof-of-concept
- Affected component (`bay`, `bayd`, `bay-runtime`, `bay-builder`, `bay-desktop`, or installer)
- Operating system, WSL 2 / kernel version, and Bay version

We aim to acknowledge reports within 72 hours and provide an assessment or
remediation timeline promptly.

## Security Model

Bay is designed around rootless container execution:

- **Unprivileged daemon:** `bayd` runs under an unprivileged Linux user inside a
  rootless user namespace (`unshare --user --map-root-user --map-auto`) mapped via
  `/etc/subuid` and `/etc/subgid`.
- **Capability bounding:** Containers receive the standard non-privileged OCI
  capability set by default (no `--privileged` escalation), support `--cap-drop`,
  and drop effective/permitted capabilities for non-root users.
- **Namespace isolation:** Each container runs in isolated PID, mount, IPC, UTS,
  and network namespaces with masked and read-only `/proc` paths.
- **Symlink-safe filesystem operations:** Image layer extraction, whiteouts,
  volume deletion, and build context staging validate paths against directory
  traversal and symlink escapes.
