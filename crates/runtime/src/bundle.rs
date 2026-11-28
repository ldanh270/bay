use crate::Process;
use serde_json::{Value, json};
use std::{fs, fs::OpenOptions, io, path::Path};

/// Default Linux capabilities matching Docker's standard unprivileged container profile.
pub const DEFAULT_CAPABILITIES: &[&str] = &[
    "CAP_CHOWN",
    "CAP_DAC_OVERRIDE",
    "CAP_FSETID",
    "CAP_FOWNER",
    "CAP_MKNOD",
    "CAP_NET_RAW",
    "CAP_SETGID",
    "CAP_SETUID",
    "CAP_SETFCAP",
    "CAP_SETPCAP",
    "CAP_NET_BIND_SERVICE",
    "CAP_SYS_CHROOT",
    "CAP_KILL",
    "CAP_AUDIT_WRITE",
];

#[derive(Clone, Debug, Default)]
pub struct SecurityOptions {
    pub cap_drop: Vec<String>,
    pub no_new_privileges: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum UserNamespace {
    Single { uid: u32, gid: u32 },
    Inherited { max_uid: u32, max_gid: u32 },
}

/// Returns `(max_uid, max_gid)` when the current process already runs as UID 0
/// inside a multi-UID/GID user namespace (or as real root with a full ID map).
#[cfg(target_os = "linux")]
pub fn current_uid_gid_bounds() -> Option<(u32, u32)> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let euid = status.lines().find_map(|line| {
        let rest = line.strip_prefix("Uid:")?;
        let mut fields = rest.split_whitespace();
        let _real = fields.next()?;
        fields.next()?.parse::<u32>().ok()
    })?;
    if euid != 0 {
        return None;
    }
    let max_uid = parse_id_map(&fs::read_to_string("/proc/self/uid_map").ok()?)?;
    let max_gid = parse_id_map(&fs::read_to_string("/proc/self/gid_map").ok()?)?;
    (max_uid > 0 && max_gid > 0).then_some((max_uid, max_gid))
}

#[cfg(not(target_os = "linux"))]
pub fn current_uid_gid_bounds() -> Option<(u32, u32)> {
    None
}

#[cfg(any(target_os = "linux", test))]
fn parse_id_map(content: &str) -> Option<u32> {
    let mut ranges: Vec<(u64, u64)> = content
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let inside = fields.next()?.parse::<u64>().ok()?;
            let _outside = fields.next()?.parse::<u64>().ok()?;
            let length = fields.next()?.parse::<u64>().ok()?;
            Some((inside, length))
        })
        .collect();
    ranges.sort_by_key(|&(start, _)| start);
    let mut contiguous_end = 0u64;
    for (start, length) in ranges {
        if start > contiguous_end {
            break;
        }
        contiguous_end = contiguous_end.max(start.saturating_add(length));
    }
    contiguous_end
        .checked_sub(1)
        .map(|max| max.min(u32::MAX as u64) as u32)
}

/// Resolve a Docker-style user spec (`""`, `"uid"`, `"uid:gid"`, `"user"`, `"user:group"`)
/// against `<rootfs>/etc/passwd` and `<rootfs>/etc/group`, validating against mapped bounds.
pub fn resolve_user(
    rootfs: &Path,
    spec: &str,
    max_uid: u32,
    max_gid: u32,
) -> io::Result<(u32, u32)> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Ok((0, 0));
    }
    let (user_part, group_part) = match spec.split_once(':') {
        Some((user, group)) => (user.trim(), Some(group.trim())),
        None => (spec, None),
    };
    let (uid, default_gid) = if user_part.is_empty() || user_part == "root" {
        (0, 0)
    } else if let Ok(uid) = user_part.parse::<u32>() {
        let gid = lookup_passwd_by_uid(rootfs, uid).unwrap_or(0);
        (uid, gid)
    } else {
        lookup_passwd_by_name(rootfs, user_part).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unable to resolve user {user_part:?} in /etc/passwd"),
            )
        })?
    };
    let gid = match group_part {
        None | Some("") => default_gid,
        Some("root") => 0,
        Some(group) => {
            if let Ok(gid) = group.parse::<u32>() {
                gid
            } else {
                lookup_group_by_name(rootfs, group).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("unable to resolve group {group:?} in /etc/group"),
                    )
                })?
            }
        }
    };
    if uid > max_uid || gid > max_gid {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            if max_uid == 0 && max_gid == 0 {
                "user is outside the single-UID/GID map"
            } else {
                "user is outside the mapped UID/GID range"
            },
        ));
    }
    Ok((uid, gid))
}

fn lookup_passwd_by_name(rootfs: &Path, name: &str) -> Option<(u32, u32)> {
    let content = fs::read_to_string(rootfs.join("etc/passwd")).ok()?;
    for line in content.lines() {
        let mut fields = line.split(':');
        let entry_name = fields.next()?;
        let _password = fields.next()?;
        let uid = fields.next()?.parse::<u32>().ok()?;
        let gid = fields.next()?.parse::<u32>().ok()?;
        if entry_name == name {
            return Some((uid, gid));
        }
    }
    None
}

fn lookup_passwd_by_uid(rootfs: &Path, target_uid: u32) -> Option<u32> {
    let content = fs::read_to_string(rootfs.join("etc/passwd")).ok()?;
    for line in content.lines() {
        let mut fields = line.split(':');
        let _name = fields.next()?;
        let _password = fields.next()?;
        let uid = fields.next()?.parse::<u32>().ok()?;
        let gid = fields.next()?.parse::<u32>().ok()?;
        if uid == target_uid {
            return Some(gid);
        }
    }
    None
}

fn lookup_group_by_name(rootfs: &Path, name: &str) -> Option<u32> {
    let content = fs::read_to_string(rootfs.join("etc/group")).ok()?;
    for line in content.lines() {
        let mut fields = line.split(':');
        let entry_name = fields.next()?;
        let _password = fields.next()?;
        let gid = fields.next()?.parse::<u32>().ok()?;
        if entry_name == name {
            return Some(gid);
        }
    }
    None
}

fn effective_capabilities(cap_drop: &[String]) -> Vec<String> {
    let mut dropped_all = false;
    let mut dropped = Vec::new();
    for cap in cap_drop {
        let normalized = cap.trim().to_ascii_uppercase();
        if normalized == "ALL" {
            dropped_all = true;
            break;
        }
        let full = if normalized.starts_with("CAP_") {
            normalized
        } else {
            format!("CAP_{normalized}")
        };
        dropped.push(full);
    }
    if dropped_all {
        return Vec::new();
    }
    DEFAULT_CAPABILITIES
        .iter()
        .filter(|cap| !dropped.iter().any(|drop| drop == *cap))
        .map(|cap| (*cap).to_owned())
        .collect()
}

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

/// Write the OCI config in a private staging bundle for the rootless profile.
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
    write_rootless_configured(
        bundle,
        process,
        UserNamespace::Single { uid, gid },
        read_only,
        bind_mounts,
        None,
        &SecurityOptions::default(),
    )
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
    write_rootless_configured(
        bundle,
        process,
        UserNamespace::Single { uid: 0, gid: 0 },
        read_only,
        bind_mounts,
        Some(network),
        &SecurityOptions::default(),
    )
}

pub fn write_rootless_configured(
    bundle: &Path,
    process: &Process,
    userns: UserNamespace,
    read_only: bool,
    bind_mounts: &[BindMount],
    network: Option<NetworkHook<'_>>,
    security: &SecurityOptions,
) -> io::Result<()> {
    let rootfs = bundle.join("rootfs");
    if !fs::symlink_metadata(&rootfs)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "bundle rootfs must be a directory",
        ));
    }
    let (max_uid, max_gid) = match userns {
        UserNamespace::Single { .. } => (0, 0),
        UserNamespace::Inherited { max_uid, max_gid } => (max_uid, max_gid),
    };
    let (proc_uid, proc_gid) = resolve_user(&rootfs, &process.user, max_uid, max_gid)?;
    let bounding = effective_capabilities(&security.cap_drop);
    let active = if proc_uid == 0 {
        bounding.clone()
    } else {
        Vec::new()
    };

    let mut namespaces = vec![
        json!({ "type": "pid" }),
        json!({ "type": "ipc" }),
        json!({ "type": "uts" }),
        json!({ "type": "mount" }),
        json!({ "type": "network" }),
    ];
    let mut linux = json!({
        "maskedPaths": ["/proc/kcore", "/proc/keys", "/proc/sched_debug", "/proc/timer_list"],
        "readonlyPaths": ["/proc/bus", "/proc/fs", "/proc/irq", "/proc/sys", "/proc/sysrq-trigger"]
    });
    if let UserNamespace::Single { uid, gid } = userns {
        namespaces.push(json!({ "type": "user" }));
        linux["uidMappings"] = json!([{ "hostID": uid, "containerID": 0, "size": 1 }]);
        linux["gidMappings"] = json!([{ "hostID": gid, "containerID": 0, "size": 1 }]);
    }
    linux["namespaces"] = Value::Array(namespaces);

    let mut config = json!({
        "ociVersion": "1.0.2",
        "root": { "path": "rootfs", "readonly": read_only },
        "hostname": "rdocker",
        "process": {
            "terminal": false,
            "user": { "uid": proc_uid, "gid": proc_gid },
            "args": process.args,
            "cwd": process.cwd,
            "env": process.env,
            "noNewPrivileges": security.no_new_privileges,
            "capabilities": {
                "bounding": bounding,
                "effective": active,
                "permitted": active,
                "inheritable": [],
                "ambient": []
            }
        },
        "mounts": [
            { "destination": "/proc", "type": "proc", "source": "proc", "options": ["nosuid", "noexec", "nodev"] },
            { "destination": "/dev", "type": "tmpfs", "source": "tmpfs", "options": ["nosuid", "noexec", "mode=755", "size=65536k"] },
            { "destination": "/dev/pts", "type": "devpts", "source": "devpts", "options": ["nosuid", "noexec", "newinstance", "ptmxmode=0666", "mode=0620"] },
            { "destination": "/dev/shm", "type": "tmpfs", "source": "shm", "options": ["nosuid", "noexec", "nodev", "mode=1777", "size=65536k"] }
        ],
        "linux": linux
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

#[cfg(test)]
mod tests {
    use super::parse_id_map;

    #[test]
    fn parses_contiguous_rootless_id_maps() {
        assert_eq!(parse_id_map("         0       1000          1\n"), Some(0));
        assert_eq!(
            parse_id_map("         0       1000          1\n         1     100000      65536\n"),
            Some(65536)
        );
        assert_eq!(parse_id_map(""), None);
    }
}
