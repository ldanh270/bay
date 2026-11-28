use crate::{filesystem, frontend::RunMount, invalid, solve::lock_file};
use rdocker_runtime::bundle::BindMount;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub(crate) struct RunMounts<'a> {
    root: &'a Path,
    pub(crate) binds: Vec<BindMount>,
    pub(crate) tmpfs: Vec<Value>,
    locks: Vec<File>,
    created: Vec<Placeholder>,
}

struct Placeholder {
    path: PathBuf,
    directory: bool,
    device: u64,
    inode: u64,
}

impl<'a> RunMounts<'a> {
    pub(crate) fn bind_resolver(&mut self, source: &Path) -> io::Result<()> {
        let target = self.target("/etc/resolv.conf")?;
        let target_path =
            Path::new("/").join(target.strip_prefix(self.root).expect("resolver under root"));
        let covered = self
            .binds
            .iter()
            .map(BindMount::destination)
            .chain(
                self.tmpfs
                    .iter()
                    .filter_map(|mount| mount["destination"].as_str()),
            )
            .any(|destination| {
                target_path.starts_with(destination)
                    || Path::new("/etc/resolv.conf").starts_with(destination)
            });
        if covered {
            return Ok(());
        }
        let source = source
            .to_str()
            .ok_or_else(|| invalid("build resolver path is not UTF-8"))?;
        let target_path = target_path
            .to_str()
            .ok_or_else(|| invalid("build resolver target is not UTF-8"))?;
        self.ensure_target(&target, false)?;
        self.binds.push(BindMount::new(source, target_path, true)?);
        Ok(())
    }

    pub(crate) async fn prepare(
        root: &'a Path,
        context: &Path,
        data: &Path,
        mounts: &[RunMount],
        expand: impl Fn(&str) -> String,
        canceled: &AtomicBool,
    ) -> io::Result<Self> {
        let mut prepared = Self {
            root,
            binds: Vec::new(),
            tmpfs: Vec::new(),
            locks: Vec::new(),
            created: Vec::new(),
        };
        if mounts.is_empty() {
            return Ok(prepared);
        }
        let locks = data.join("mount-locks");
        let caches = data.join("mount-cache");
        fs::create_dir_all(&locks)?;
        fs::create_dir_all(&caches)?;
        let mut targets = BTreeSet::new();
        let mut locked = BTreeSet::new();

        for mount in mounts {
            let target = expand(match mount {
                RunMount::Bind { target, .. }
                | RunMount::Tmpfs { target, .. }
                | RunMount::Cache { target, .. } => target,
            });
            let resolved = prepared.target(&target)?;
            if targets.iter().any(|existing: &PathBuf| {
                resolved.starts_with(existing) || existing.starts_with(&resolved)
            }) {
                return Err(invalid(format!("overlapping RUN mount target {target:?}")));
            }
            targets.insert(resolved.clone());
            let destination = Path::new("/").join(
                resolved
                    .strip_prefix(root)
                    .expect("mount target under root"),
            );
            let destination = destination
                .to_str()
                .ok_or_else(|| invalid("RUN mount target is not UTF-8"))?;
            match mount {
                RunMount::Bind { source, .. } => {
                    let source = filesystem::resolve(context, Path::new(&expand(source)), true)?;
                    let metadata = source.symlink_metadata().map_err(|error| {
                        if error.kind() == io::ErrorKind::NotFound {
                            invalid(format!(
                                "RUN context bind source does not exist: {}",
                                source
                                    .strip_prefix(context)
                                    .expect("bind source under context")
                                    .display()
                            ))
                        } else {
                            error
                        }
                    })?;
                    if !metadata.is_file() && !metadata.is_dir() {
                        return Err(invalid(
                            "RUN context bind source must be a file or directory",
                        ));
                    }
                    let source = source
                        .to_str()
                        .ok_or_else(|| invalid("RUN bind source is not UTF-8"))?;
                    prepared.ensure_target(&resolved, metadata.is_dir())?;
                    prepared
                        .binds
                        .push(BindMount::new(source, destination, true)?);
                }
                RunMount::Tmpfs { size, .. } => {
                    prepared.ensure_target(&resolved, true)?;
                    let mut options = vec![
                        "nosuid".to_owned(),
                        "nodev".to_owned(),
                        "mode=1777".to_owned(),
                    ];
                    if let Some(size) = size {
                        options.push(format!("size={}", bytes(&expand(size))?));
                    }
                    prepared.tmpfs.push(json!({"destination": destination, "type": "tmpfs", "source": "tmpfs", "options": options}));
                }
                RunMount::Cache {
                    id, locked: lock, ..
                } => {
                    let id = id.as_deref().map(&expand).unwrap_or(target);
                    if id.is_empty() {
                        return Err(invalid("RUN cache mount id must not be empty"));
                    }
                    let key = format!("{:x}", Sha256::digest(id.as_bytes()));
                    let source = caches.join(&key);
                    fs::create_dir_all(&source)?;
                    if *lock {
                        locked.insert(locks.join(key));
                    }
                    let source = source
                        .to_str()
                        .ok_or_else(|| invalid("RUN cache directory is not UTF-8"))?;
                    prepared.ensure_target(&resolved, true)?;
                    prepared
                        .binds
                        .push(BindMount::new(source, destination, false)?);
                }
            }
        }
        for path in locked {
            prepared.locks.push(lock_file(&path, canceled).await?);
        }
        Ok(prepared)
    }

    fn target(&self, target: &str) -> io::Result<PathBuf> {
        if !target.starts_with('/') {
            return Err(invalid("RUN mount target must be absolute"));
        }
        let relative = filesystem::normalize(Path::new(target))?;
        if relative
            .components()
            .next()
            .is_none_or(|part| matches!(part.as_os_str().to_str(), Some("proc" | "sys" | "dev")))
        {
            return Err(invalid(
                "RUN mount target overlaps a protected runtime mount",
            ));
        }
        let resolved = filesystem::resolve(self.root, &relative, true)?;
        let relative = resolved
            .strip_prefix(self.root)
            .expect("mount target under root");
        if relative
            .components()
            .next()
            .is_none_or(|part| matches!(part.as_os_str().to_str(), Some("proc" | "sys" | "dev")))
        {
            return Err(invalid(
                "RUN mount symlink resolves to a protected runtime mount",
            ));
        }
        Ok(resolved)
    }

    fn ensure_target(&mut self, path: &Path, directory: bool) -> io::Result<()> {
        match path.symlink_metadata() {
            Ok(metadata) if directory && metadata.is_dir() || !directory && metadata.is_file() => {
                return Ok(());
            }
            Ok(_) => return Err(invalid("RUN mount target has an incompatible type")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if let Some(parent) = path.parent() {
            self.ensure_target(parent, true)?;
        }
        if directory {
            fs::create_dir(path)?;
        } else {
            File::create_new(path)?;
        }
        let metadata = path.symlink_metadata()?;
        self.created.push(Placeholder {
            path: path.to_owned(),
            directory,
            device: metadata.dev(),
            inode: metadata.ino(),
        });
        Ok(())
    }

    pub(crate) fn cleanup(self) -> io::Result<()> {
        for entry in self.created.iter().rev() {
            let relative = entry
                .path
                .strip_prefix(self.root)
                .expect("mount placeholder under root");
            if filesystem::resolve(self.root, relative, false)? != entry.path {
                continue;
            }
            match entry.path.symlink_metadata() {
                Ok(metadata) if metadata.dev() == entry.device && metadata.ino() == entry.inode => {
                    let removal = if entry.directory {
                        fs::remove_dir(&entry.path)
                    } else {
                        fs::remove_file(&entry.path)
                    };
                    match removal {
                        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {}
                        result => result?,
                    }
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

fn bytes(value: &str) -> io::Result<u64> {
    let split = value
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(value.len());
    let units = match value[split..].to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" | "kib" => 1024,
        "m" | "mb" | "mib" => 1024 * 1024,
        "g" | "gb" | "gib" => 1024 * 1024 * 1024,
        _ => return Err(invalid("invalid RUN tmpfs size unit")),
    };
    value[..split]
        .parse::<u64>()
        .ok()
        .and_then(|size| size.checked_mul(units))
        .filter(|size| *size != 0)
        .ok_or_else(|| invalid("invalid RUN tmpfs size"))
}
