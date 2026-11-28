use crate::{
    filesystem::{Entry, Kind, Tree, whiteout_prefix},
    frontend::architecture,
    invalid,
};
use rdocker_images::{BlobStore, rootfs::apply_layer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, Cursor, Seek},
    os::unix::ffi::OsStrExt,
    path::Path,
};
use tar::{Builder, EntryType, Header};

const MANIFEST_TYPE: &str = "application/vnd.oci.image.manifest.v1+json";
const CONFIG_TYPE: &str = "application/vnd.oci.image.config.v1+json";
const LAYER_TYPE: &str = "application/vnd.oci.image.layer.v1.tar";

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    media_type: String,
    digest: String,
    size: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u8,
    media_type: String,
    config: Descriptor,
    layers: Vec<Descriptor>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct CachedImage {
    pub id: String,
    pub config_json: String,
    pub manifest_json: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Image {
    config: Value,
    layers: Vec<Descriptor>,
}

pub struct BuiltImage {
    pub id: String,
    pub manifest_digest: String,
    pub config_json: String,
    pub manifest_json: String,
    pub size: i64,
}

impl Image {
    pub(crate) fn empty() -> Self {
        Self {
            config: json!({
                "architecture": architecture(),
                "os": "linux",
                "config": { "Env": ["PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"] },
                "rootfs": {"type": "layers", "diff_ids": []},
                "history": []
            }),
            layers: Vec::new(),
        }
    }

    pub(crate) fn load(base: &CachedImage) -> io::Result<Self> {
        #[derive(Deserialize)]
        struct BaseManifest {
            layers: Vec<Descriptor>,
        }
        let manifest: BaseManifest =
            serde_json::from_str(&base.manifest_json).map_err(io::Error::other)?;
        let mut config: Value =
            serde_json::from_str(&base.config_json).map_err(io::Error::other)?;
        if config["os"] != "linux" || config["architecture"] != architecture() {
            return Err(invalid(format!(
                "base image does not target linux/{}",
                architecture()
            )));
        }
        if config["rootfs"]["type"] != "layers"
            || config["rootfs"]["diff_ids"]
                .as_array()
                .is_none_or(|ids| ids.len() != manifest.layers.len())
        {
            return Err(invalid("base image rootfs metadata is invalid"));
        }
        if config["config"].is_null() {
            config["config"] = json!({});
        }
        if !config["config"].is_object() {
            return Err(invalid("base image configuration is invalid"));
        }
        Ok(Self {
            config,
            layers: manifest.layers,
        })
    }

    pub(crate) fn settings(&mut self) -> &mut Value {
        &mut self.config["config"]
    }

    pub(crate) fn extract(&self, blobs: &BlobStore, destination: &Path) -> io::Result<()> {
        for layer in &self.layers {
            apply_layer(destination, &blobs.path(&layer.digest)?, &layer.media_type)?;
        }
        Ok(())
    }

    pub(crate) fn has_blobs(&self, blobs: &BlobStore) -> bool {
        self.layers.iter().all(|layer| {
            blobs
                .path(&layer.digest)
                .and_then(fs::metadata)
                .is_ok_and(|metadata| metadata.len() == layer.size)
        })
    }

    pub(crate) fn layer(
        &mut self,
        blobs: &BlobStore,
        root: &Path,
        before: &Tree,
        after: &Tree,
    ) -> io::Result<()> {
        let removed = before
            .keys()
            .filter(|path| {
                !after.contains_key(*path)
                    && path.parent().is_none_or(|parent| {
                        parent.as_os_str().is_empty()
                            || after
                                .get(parent)
                                .is_some_and(|entry| entry.kind == Kind::Directory)
                    })
            })
            .collect::<Vec<_>>();
        let changed = after
            .iter()
            .filter(|(path, entry)| before.get(*path) != Some(*entry))
            .collect::<Vec<_>>();
        if removed.is_empty() && changed.is_empty() {
            self.history(true)?;
            return Ok(());
        }

        let mut layer = tempfile::tempfile()?;
        let mut archive = Builder::new(&mut layer);
        for path in removed {
            let file = path.file_name().expect("path in snapshot has a name");
            let whiteout = path.with_file_name(whiteout_prefix(file));
            let mut header = Header::new_gnu();
            header.set_mode(0);
            header.set_size(0);
            archive.append_data(&mut header, whiteout, io::empty())?;
        }

        let uid = unsafe { libc::geteuid() };
        let gid = unsafe { libc::getegid() };
        for (path, entry) in changed {
            if path
                .file_name()
                .is_some_and(|name| name.as_bytes().starts_with(b".wh."))
            {
                return Err(invalid(format!(
                    "build produced a reserved OCI whiteout name {}",
                    path.display()
                )));
            }
            let mut header = header(entry, uid, gid);
            match &entry.kind {
                Kind::Directory => {
                    header.set_entry_type(EntryType::Directory);
                    archive.append_data(&mut header, path, io::empty())?;
                }
                Kind::File(_) => {
                    let file = File::open(root.join(path))?;
                    header.set_size(file.metadata()?.len());
                    archive.append_data(&mut header, path, file)?;
                }
                Kind::Symlink(target) => {
                    header.set_entry_type(EntryType::Symlink);
                    archive.append_link(&mut header, path, OsStr::from_bytes(target))?;
                }
            }
        }
        archive.into_inner()?;
        layer.rewind()?;
        let mut sha = Sha256::new();
        let size = io::copy(&mut layer, &mut sha)?;
        layer.rewind()?;
        let digest = format!("sha256:{:x}", sha.finalize());
        blobs.ingest(&digest, size, layer)?;
        self.config["rootfs"]["diff_ids"]
            .as_array_mut()
            .expect("validated diff_ids")
            .push(json!(digest));
        self.layers.push(Descriptor {
            media_type: LAYER_TYPE.to_owned(),
            digest,
            size,
        });
        self.history(false)
    }

    fn history(&mut self, empty_layer: bool) -> io::Result<()> {
        if self.config["history"].is_null() {
            self.config["history"] = json!([]);
        }
        let history = self.config["history"]
            .as_array_mut()
            .ok_or_else(|| invalid("invalid base image history"))?;
        history.push(json!({"created_by": "rdocker build", "empty_layer": empty_layer}));
        Ok(())
    }

    pub(crate) fn publish(self, blobs: &BlobStore) -> io::Result<BuiltImage> {
        let config_json = serde_json::to_string(&self.config).map_err(io::Error::other)?;
        let config = ingest_json(blobs, CONFIG_TYPE, &config_json)?;
        let id = config.digest.clone();
        let size = self
            .layers
            .iter()
            .try_fold(config.size, |size, layer| size.checked_add(layer.size))
            .and_then(|size| i64::try_from(size).ok())
            .ok_or_else(|| invalid("built image size overflow"))?;
        let manifest_json = serde_json::to_string(&Manifest {
            schema_version: 2,
            media_type: MANIFEST_TYPE.to_owned(),
            config,
            layers: self.layers,
        })
        .map_err(io::Error::other)?;
        let manifest = ingest_json(blobs, MANIFEST_TYPE, &manifest_json)?;
        Ok(BuiltImage {
            id,
            manifest_digest: manifest.digest,
            config_json,
            manifest_json,
            size,
        })
    }
}

fn header(entry: &Entry, host_uid: u32, host_gid: u32) -> Header {
    let mut header = Header::new_gnu();
    header.set_mode(entry.mode);
    header.set_uid(if entry.uid == host_uid {
        0
    } else {
        u64::from(entry.uid)
    });
    header.set_gid(if entry.gid == host_gid {
        0
    } else {
        u64::from(entry.gid)
    });
    header.set_mtime(entry.mtime);
    header.set_size(0);
    header
}

fn ingest_json(blobs: &BlobStore, media_type: &str, contents: &str) -> io::Result<Descriptor> {
    let digest = format!("sha256:{:x}", Sha256::digest(contents.as_bytes()));
    let size = contents.len() as u64;
    blobs.ingest(&digest, size, Cursor::new(contents))?;
    Ok(Descriptor {
        media_type: media_type.to_owned(),
        digest,
        size,
    })
}
