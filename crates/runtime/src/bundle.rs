use crate::Process;
use serde_json::{Value, json};
use std::{fs, fs::OpenOptions, io, path::Path};

pub struct BindMount {
    source: String,
    destination: String,
    read_only: bool,
}

impl BindMount {
    pub fn new(source: &str, destination: &str, read_only: bool) -> io::Result<Self> {
        if !Path::new(source).is_absolute() || source.contains('\0') {
            return Err(invalid_mount("bind source must be an absolute host path"));
        }
        if !destination.starts_with('/')
            || destination.contains('\0')
            || destination
                .split('/')
                .any(|part| matches!(part, "." | ".."))
        {
            return Err(invalid_mount(
                "bind target must be absolute without dot segments",
            ));
        }
        let parts: Vec<_> = destination
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        if parts
            .first()
            .is_none_or(|part| matches!(*part, "proc" | "sys" | "dev"))
        {
            return Err(invalid_mount(
                "bind target overlaps a protected runtime mount",
            ));
        }
        Ok(Self {
            source: source.into(),
            destination: format!("/{}", parts.join("/")),
            read_only,
        })
    }

    pub fn destination(&self) -> &str {
        &self.destination
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn check_source(&self) -> io::Result<()> {
        let metadata = fs::metadata(&self.source).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                invalid_mount(format!("bind source {:?} does not exist", self.source))
            } else {
                error
            }
        })?;
        if !metadata.is_dir() && !metadata.is_file() {
            return Err(invalid_mount(
                "bind source must be a directory or regular file",
            ));
        }
        Ok(())
    }

    fn oci(&self) -> Value {
        json!({"destination": self.destination, "type": "bind", "source": self.source,
            "options": ["rbind", "rprivate", if self.read_only { "ro" } else { "rw" }]})
    }
}

fn invalid_mount(message: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// Write the OCI config in a private staging bundle for the single-UID profile.
pub fn write_rootless(
    bundle: &Path,
    process: &Process,
    uid: u32,
    gid: u32,
    read_only: bool,
) -> io::Result<()> {
    write_rootless_with_mounts(bundle, process, uid, gid, read_only, &[])
}

pub fn write_rootless_with_mounts(
    bundle: &Path,
    process: &Process,
    uid: u32,
    gid: u32,
    read_only: bool,
    bind_mounts: &[BindMount],
) -> io::Result<()> {
    write_rootless_config(bundle, process, uid, gid, read_only, bind_mounts, None)
}

pub struct NetworkHook<'a> {
    pub daemon: &'a Path,
    pub interface: &'a str,
    pub address: u8,
}

pub fn write_rootless_networked(
    bundle: &Path,
    process: &Process,
    read_only: bool,
    bind_mounts: &[BindMount],
    network: NetworkHook<'_>,
) -> io::Result<()> {
    // Youki is launched inside the gateway's user namespace, with UID/GID 0.
    write_rootless_config(bundle, process, 0, 0, read_only, bind_mounts, Some(network))
}

fn write_rootless_config(
    bundle: &Path,
    process: &Process,
    uid: u32,
    gid: u32,
    read_only: bool,
    bind_mounts: &[BindMount],
    network: Option<NetworkHook<'_>>,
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

    let mut config = json!({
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
    if let Value::Array(mounts) = &mut config["mounts"] {
        mounts.extend(bind_mounts.iter().map(BindMount::oci));
    }
    if let Some(network) = network {
        config["hooks"] = json!({"createRuntime": [{
            "path": network.daemon,
            "args": [network.daemon, "--network-hook", network.address.to_string(), network.interface],
            "env": ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"],
            "timeout": 5,
        }]});
    }
    let mut destination = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(bundle.join("config.json"))?;
    serde_json::to_writer(&mut destination, &config).map_err(io::Error::other)?;
    destination.sync_all()
}
