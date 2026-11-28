use crate::invalid;
use regex::{Regex, RegexBuilder};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::{self, File, FileTimes, Metadata, OpenOptions},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
        },
    },
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Entry {
    pub(crate) mode: u32,
    pub(crate) uid: u32,
    pub(crate) gid: u32,
    pub(crate) mtime: u64,
    pub(crate) kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) enum Kind {
    Directory,
    File([u8; 32]),
    Symlink(Vec<u8>),
}

pub(crate) type Tree = BTreeMap<PathBuf, Entry>;

pub(crate) fn snapshot(root: &Path) -> io::Result<Tree> {
    fn collect(root: &Path, prefix: &Path, tree: &mut Tree) -> io::Result<()> {
        for child in fs::read_dir(root.join(prefix))? {
            let child = child?;
            let path = prefix.join(child.file_name());
            let metadata = child.path().symlink_metadata()?;
            let kind = if metadata.is_dir() {
                collect(root, &path, tree)?;
                Kind::Directory
            } else if metadata.is_file() {
                let mut hash = Sha256::new();
                io::copy(&mut File::open(child.path())?, &mut hash)?;
                Kind::File(hash.finalize().into())
            } else if metadata.is_symlink() {
                Kind::Symlink(fs::read_link(child.path())?.into_os_string().into_vec())
            } else {
                return Err(invalid(format!(
                    "unsupported build filesystem entry {}",
                    path.display()
                )));
            };
            tree.insert(
                path,
                Entry {
                    uid: metadata.uid(),
                    gid: metadata.gid(),
                    mode: metadata.mode() & 0o7777,
                    mtime: metadata.mtime().try_into().unwrap_or(0),
                    kind,
                },
            );
        }
        Ok(())
    }
    let mut tree = Tree::new();
    collect(root, Path::new(""), &mut tree)?;
    Ok(tree)
}

pub(crate) struct Ignore(Vec<(bool, Regex)>);

impl Ignore {
    pub(crate) fn load(context: &Path, recipe: &Path) -> io::Result<Self> {
        fn read_ignore(path: &Path) -> io::Result<String> {
            let mut contents = String::new();
            let limit = 1024 * 1024;
            open_file(path)?
                .take(limit + 1)
                .read_to_string(&mut contents)?;
            if contents.len() as u64 > limit {
                return Err(invalid(".dockerignore exceeds the size limit"));
            }
            Ok(contents)
        }
        let mut specific = recipe.as_os_str().to_owned();
        specific.push(".dockerignore");
        let contents = match read_ignore(Path::new(&specific)) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match read_ignore(&context.join(".dockerignore")) {
                    Ok(contents) => contents,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
                    Err(error) => return Err(error),
                }
            }
            Err(error) => return Err(error),
        };
        let mut patterns = Vec::new();
        for line in contents.trim_start_matches('\u{feff}').lines() {
            if line.starts_with('#') {
                continue;
            }
            let line = line.trim();
            let (excluded, pattern) = line
                .strip_prefix('!')
                .map_or((true, line), |pattern| (false, pattern.trim()));
            let path = normalize(Path::new(pattern))?;
            if !path.as_os_str().is_empty() {
                patterns.push((excluded, glob(&path.to_string_lossy())?));
            }
        }
        Ok(Self(patterns))
    }

    fn excludes(&self, path: &Path) -> bool {
        self.0
            .iter()
            .rev()
            .find_map(|(excluded, pattern)| {
                path.ancestors()
                    .any(|part| pattern.is_match(&part.to_string_lossy()))
                    .then_some(*excluded)
            })
            .unwrap_or(false)
    }
}

pub(crate) fn glob(pattern: &str) -> io::Result<Regex> {
    let mut result = String::from("^");
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '*' if chars.next_if_eq(&'*').is_some() => {
                if chars.next_if_eq(&'/').is_some() {
                    result.push_str("(?:.*/)?");
                } else {
                    result.push_str(".*");
                }
            }
            '*' => result.push_str("[^/]*"),
            '?' => result.push_str("[^/]"),
            '[' => {
                result.push('[');
                if chars.next_if_eq(&'!').is_some() {
                    result.push('^');
                }
                for item in chars.by_ref() {
                    result.push(item);
                    if item == ']' {
                        break;
                    }
                }
            }
            '\\' => {
                let escaped = chars
                    .next()
                    .ok_or_else(|| invalid("trailing glob escape"))?;
                result.push_str(&regex::escape(&escaped.to_string()));
            }
            literal => result.push_str(&regex::escape(&literal.to_string())),
        }
    }
    result.push('$');
    RegexBuilder::new(&result)
        .dot_matches_new_line(true)
        .build()
        .map_err(|error| invalid(format!("invalid path pattern {pattern:?}: {error}")))
}

pub(crate) fn stage_context(source: &Path, destination: &Path, ignore: &Ignore) -> io::Result<()> {
    let source = open_dir(source)?;
    copy_context_dir(&source, destination, Path::new(""), ignore)
}

fn copy_context_dir(
    dir: &File,
    destination: &Path,
    prefix: &Path,
    ignore: &Ignore,
) -> io::Result<()> {
    // A directory descriptor pins each ancestor while entries are opened with O_NOFOLLOW.
    let anchor = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    for child in fs::read_dir(&anchor)? {
        let child = child?;
        let relative = prefix.join(child.file_name());
        let excluded = ignore.excludes(&relative);
        let source = anchor.join(child.file_name());
        let target = destination.join(&relative);
        let metadata = source.symlink_metadata()?;
        if metadata.is_dir() {
            if excluded && !ignore.0.iter().any(|(excluded, _)| !excluded) {
                continue;
            }
            let subdir = open_dir(&source)?;
            if !excluded {
                fs::create_dir_all(&target)?;
            }
            copy_context_dir(&subdir, destination, &relative, ignore)?;
            if target.is_dir() {
                copy_metadata(&target, &metadata, None)?;
            }
        } else if !excluded {
            if !metadata.is_file() && !metadata.is_symlink() {
                return Err(invalid(format!(
                    "unsupported context entry {}",
                    relative.display()
                )));
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            if metadata.is_symlink() {
                symlink(fs::read_link(&source)?, &target)?;
            } else {
                let mut input = open_file(&source)?;
                let metadata = input.metadata()?;
                let mut output = File::create_new(&target)?;
                io::copy(&mut input, &mut output)?;
                copy_metadata(&target, &metadata, None)?;
            }
        }
    }
    Ok(())
}

fn open_dir(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

pub(crate) fn open_file(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("build source is not a regular file"));
    }
    Ok(file)
}

pub(crate) fn normalize(path: &Path) -> io::Result<PathBuf> {
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) if !name.as_bytes().contains(&0) => clean.push(name),
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            _ => return Err(invalid("invalid path in build")),
        }
    }
    Ok(clean)
}

pub(crate) fn resolve(root: &Path, path: &Path, follow_final: bool) -> io::Result<PathBuf> {
    let mut remaining = path
        .components()
        .map(|component| component.as_os_str().to_owned())
        .collect::<std::collections::VecDeque<_>>();
    let mut result = PathBuf::new();
    let mut links = 0;
    while let Some(part) = remaining.pop_front() {
        match part.as_bytes() {
            b"/" => result.clear(),
            b"." => continue,
            b".." => {
                result.pop();
            }
            value => {
                if value.contains(&0) {
                    return Err(invalid("invalid path in build"));
                }
                let candidate = root.join(&result).join(&part);
                if follow_final || !remaining.is_empty() {
                    match candidate.symlink_metadata() {
                        Ok(metadata) if metadata.is_symlink() => {
                            links += 1;
                            if links > 40 {
                                return Err(invalid("too many symbolic links in build path"));
                            }
                            let target = fs::read_link(candidate)?;
                            for component in target.components().rev() {
                                remaining.push_front(component.as_os_str().to_owned());
                            }
                            continue;
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error),
                    }
                }
                result.push(part);
            }
        }
    }
    Ok(root.join(result))
}

pub(crate) fn matching_sources(root: &Path, text: &str) -> io::Result<Vec<PathBuf>> {
    let path = normalize(Path::new(text))?;
    if !text.contains(['*', '?', '[']) {
        let source = resolve(root, &path, false)?;
        source.symlink_metadata().map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                invalid(format!("COPY source {text:?} was not found"))
            } else {
                error
            }
        })?;
        return Ok(vec![source]);
    }
    let pattern = glob(&path.to_string_lossy())?;
    fn walk(root: &Path, dir: &Path, pattern: &Regex, result: &mut Vec<PathBuf>) -> io::Result<()> {
        for child in fs::read_dir(dir)? {
            let child = child?;
            let path = child.path();
            if pattern.is_match(
                &path
                    .strip_prefix(root)
                    .expect("under root")
                    .to_string_lossy(),
            ) {
                result.push(path.clone());
            }
            if child.file_type()?.is_dir() {
                walk(root, &path, pattern, result)?;
            }
        }
        Ok(())
    }
    let mut matches = Vec::new();
    walk(root, root, &pattern, &mut matches)?;
    matches.sort();
    if matches.is_empty() {
        return Err(invalid(format!(
            "COPY source pattern {text:?} matched no files"
        )));
    }
    Ok(matches)
}

pub(crate) fn copy(
    source: &Path,
    root: &Path,
    destination: &Path,
    chmod: Option<u32>,
    contents: bool,
) -> io::Result<()> {
    let metadata = source.symlink_metadata()?;
    let target = resolve(root, destination, metadata.is_dir())?;
    if metadata.is_dir() {
        fs::create_dir_all(&target)?;
        for child in fs::read_dir(source)? {
            let child = child?;
            copy(
                &child.path(),
                root,
                &destination.join(child.file_name()),
                chmod,
                false,
            )?;
        }
        if !contents {
            copy_metadata(&target, &metadata, chmod)?;
        }
    } else {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        remove_file(&target)?;
        if metadata.is_symlink() {
            symlink(fs::read_link(source)?, &target)?;
        } else {
            let mut input = open_file(source)?;
            io::copy(&mut input, &mut File::create_new(&target)?)?;
            copy_metadata(&target, &metadata, chmod)?;
        }
    }
    Ok(())
}

fn copy_metadata(target: &Path, metadata: &Metadata, chmod: Option<u32>) -> io::Result<()> {
    File::open(target)?.set_times(FileTimes::new().set_modified(metadata.modified()?))?;
    fs::set_permissions(
        target,
        fs::Permissions::from_mode(chmod.unwrap_or(metadata.mode() & 0o7777)),
    )
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub(crate) fn whiteout_prefix(name: &OsStr) -> OsString {
    let mut whiteout = OsString::from(".wh.");
    whiteout.push(name);
    whiteout
}

pub(crate) fn archive_type(path: &Path) -> io::Result<Option<&'static str>> {
    let mut probe = [0; 512];
    let mut input = open_file(path)?;
    let read = input.read(&mut probe)?;
    if read >= 2 && probe.starts_with(&[0x1f, 0x8b]) {
        let mut decoded = flate2::read::MultiGzDecoder::new(open_file(path)?);
        if decoded.read_exact(&mut probe).is_ok() && &probe[257..262] == b"ustar" {
            return Ok(Some("application/vnd.oci.image.layer.v1.tar+gzip"));
        }
    } else if read == probe.len() && &probe[257..262] == b"ustar" {
        return Ok(Some("application/vnd.oci.image.layer.v1.tar"));
    }
    Ok(None)
}
