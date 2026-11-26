use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

#[cfg(target_os = "linux")]
pub mod archive;
#[cfg(target_os = "linux")]
pub mod registry;
#[cfg(target_os = "linux")]
pub mod rootfs;

#[derive(Clone)]
pub struct BlobStore {
    sha256: PathBuf,
}

impl BlobStore {
    pub fn open(directory: impl AsRef<Path>) -> io::Result<Self> {
        let sha256 = directory.as_ref().join("sha256");
        fs::create_dir_all(&sha256)?;
        Ok(Self { sha256 })
    }

    pub fn ingest(&self, digest: &str, size: u64, source: impl Read) -> io::Result<PathBuf> {
        self.path(digest)?;
        let mut stage = self.stage()?;
        io::copy(&mut source.take(size.saturating_add(1)), &mut stage)?;
        self.commit(digest, size, stage)
    }

    pub fn path(&self, digest: &str) -> io::Result<PathBuf> {
        let hash = digest
            .strip_prefix("sha256:")
            .filter(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "expected a sha256 digest")
            })?;
        Ok(self.sha256.join(hash))
    }

    pub(crate) fn stage(&self) -> io::Result<NamedTempFile> {
        NamedTempFile::new_in(&self.sha256)
    }

    pub(crate) fn commit(
        &self,
        digest: &str,
        size: u64,
        mut stage: NamedTempFile,
    ) -> io::Result<PathBuf> {
        let path = self.path(digest)?;
        if stage.as_file().metadata()?.len() != size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "OCI blob size mismatch",
            ));
        }
        stage.rewind()?;
        let mut sha256 = Sha256::new();
        io::copy(&mut stage, &mut sha256)?;
        if format!("sha256:{:x}", sha256.finalize()) != digest {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "OCI blob digest mismatch",
            ));
        }

        stage.as_file().sync_all()?;
        match stage.persist_noclobber(&path) {
            Ok(_) => {
                #[cfg(unix)]
                fs::File::open(&self.sha256)?.sync_all()?;
            }
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.error),
        }
        Ok(path)
    }
}
