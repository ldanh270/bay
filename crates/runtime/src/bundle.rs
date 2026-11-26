use crate::Process;
use serde_json::json;
use std::{fs, fs::OpenOptions, io, path::Path};

/// Write the OCI config in a private staging bundle for the single-UID profile.
pub fn write_rootless(
    bundle: &Path,
    process: &Process,
    uid: u32,
    gid: u32,
    read_only: bool,
) -> io::Result<()> {
    if !matches!(process.user.as_str(), "" | "0" | "0:0") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "user is outside the single-UID/GID map",
        ));
    }
    if !fs::symlink_metadata(bundle.join("rootfs"))?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "bundle rootfs must be a directory",
        ));
    }

    let config = json!({
        "ociVersion": "1.0.2",
        "root": { "path": "rootfs", "readonly": read_only },
        "hostname": "rdocker",
        "process": {
            "terminal": false,
            "user": { "uid": 0, "gid": 0 },
            "args": process.args,
            "cwd": process.cwd,
            "env": process.env,
            "noNewPrivileges": true,
            "capabilities": { "bounding": [], "effective": [], "permitted": [], "inheritable": [], "ambient": [] }
        },
        "mounts": [
            { "destination": "/proc", "type": "proc", "source": "proc", "options": ["nosuid", "noexec", "nodev"] },
            { "destination": "/dev", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "noexec", "mode=755", "size=65536k"] },
            { "destination": "/dev/shm", "type": "tmpfs", "source": "shm", "options": ["nosuid", "noexec", "nodev", "mode=1777", "size=65536k"] }
        ],
        "linux": {
            "uidMappings": [{ "hostID": uid, "containerID": 0, "size": 1 }],
            "gidMappings": [{ "hostID": gid, "containerID": 0, "size": 1 }],
            "namespaces": [
                { "type": "pid" }, { "type": "ipc" }, { "type": "uts" },
                { "type": "mount" }, { "type": "network" }, { "type": "user" }
            ],
            "maskedPaths": ["/proc/kcore", "/proc/keys", "/proc/sched_debug", "/proc/timer_list"],
            "readonlyPaths": ["/proc/bus", "/proc/fs", "/proc/irq", "/proc/sys", "/proc/sysrq-trigger"]
        }
    });
    let mut destination = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(bundle.join("config.json"))?;
    serde_json::to_writer(&mut destination, &config).map_err(io::Error::other)?;
    destination.sync_all()
}
