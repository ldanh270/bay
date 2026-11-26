use flate2::read::MultiGzDecoder;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use tar::Archive;

/// Apply a verified layer to an engine-owned staging rootfs.
/// The caller discards the staging rootfs if this operation fails.
pub fn apply_layer(root: &Path, layer: &Path, media_type: &str) -> io::Result<()> {
    if !fs::symlink_metadata(root)?.is_dir() {
        return Err(invalid("rootfs must be a directory"));
    }

    // Whiteouts apply to lower layers even when listed after new entries in this layer.
    let mut lower_changes = archive(layer, media_type)?;
    for entry in lower_changes.entries()? {
        let entry = entry?;
        let path = clean(&entry.path()?)?;
        if let Some(target) = whiteout(&path) {
            apply_whiteout(root, &path, target)?;
        }
    }

    let mut layer = archive(layer, media_type)?;
    layer.set_preserve_permissions(true);
    // Ownership from the image can be applied without a UID map only as root.
    layer.set_preserve_ownerships(unsafe { libc::geteuid() } == 0);
    for entry in layer.entries()? {
        let mut entry = entry?;
        let path = clean(&entry.path()?)?;
        if path.as_os_str().is_empty() || whiteout(&path).is_some() {
            continue;
        }
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir() || kind.is_symlink() || kind.is_hard_link()) {
            return Err(invalid("unsupported OCI layer entry type"));
        }
        checked_directory(root, path.parent().unwrap_or(Path::new("")))?;
        if kind.is_hard_link() {
            let target = entry
                .link_name()?
                .ok_or_else(|| invalid("hard link has no target"))?;
            let target = clean(&target)?;
            checked_directory(root, target.parent().unwrap_or(Path::new("")))?;
            if !fs::symlink_metadata(root.join(target))?.is_file() {
                return Err(invalid("hard link target is not a regular file"));
            }
        }

        let destination = root.join(&path);
        match fs::symlink_metadata(&destination) {
            Ok(metadata) if metadata.is_dir() != kind.is_dir() => remove(&destination)?,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if !entry.unpack_in(root)? {
            return Err(invalid("OCI layer entry escapes the rootfs"));
        }
    }
    Ok(())
}

fn archive(path: &Path, media_type: &str) -> io::Result<Archive<Box<dyn Read>>> {
    let file = File::open(path)?;
    let reader: Box<dyn Read> = match media_type {
        "application/vnd.oci.image.layer.v1.tar"
        | "application/vnd.docker.image.rootfs.diff.tar" => Box::new(file),
        "application/vnd.oci.image.layer.v1.tar+gzip"
        | "application/vnd.docker.image.rootfs.diff.tar.gzip" => {
            Box::new(MultiGzDecoder::new(file))
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("unsupported OCI layer media type {media_type}"),
            ));
        }
    };
    Ok(Archive::new(reader))
}

fn clean(path: &Path) -> io::Result<PathBuf> {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(component) => result.push(component),
            Component::CurDir => {}
            _ => return Err(invalid("OCI layer entry contains an unsafe path")),
        }
    }
    Ok(result)
}

fn whiteout(path: &Path) -> Option<&[u8]> {
    path.file_name()?.as_bytes().strip_prefix(b".wh.")
}

fn apply_whiteout(root: &Path, path: &Path, target: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new(""));
    let Some(directory) = checked_directory(root, parent)? else {
        return Ok(());
    };
    if target == b".wh..opq" {
        for child in fs::read_dir(directory)? {
            remove(&child?.path())?;
        }
        return Ok(());
    }
    if target.is_empty() || target == b"." || target == b".." {
        return Err(invalid("OCI whiteout has an invalid target"));
    }
    remove(&directory.join(OsStr::from_bytes(target)))
}

fn checked_directory(root: &Path, path: &Path) -> io::Result<Option<PathBuf>> {
    let mut directory = root.to_owned();
    for component in path.components() {
        directory.push(component.as_os_str());
        match fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(invalid("OCI layer traverses a symlink or a non-directory")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    Ok(Some(directory))
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
