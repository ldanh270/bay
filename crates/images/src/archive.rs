use crate::BlobStore;
use oci_client::manifest::{OciDescriptor, OciImageManifest};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use tar::{Builder, Header};

pub struct Export {
    manifest: Vec<u8>,
    blobs: BTreeMap<String, Blob>,
}

struct Blob {
    source: PathBuf,
    size: u64,
}

impl Export {
    pub fn prepare<'a>(
        store: &BlobStore,
        images: impl IntoIterator<Item = (&'a str, Vec<&'a str>)>,
    ) -> io::Result<Self> {
        let mut metadata = Vec::new();
        let mut blobs = BTreeMap::new();
        for (manifest, tags) in images {
            let manifest: OciImageManifest =
                serde_json::from_str(manifest).map_err(io::Error::other)?;
            let config = stage_blob(store, &mut blobs, &manifest.config)?;
            let layers = manifest
                .layers
                .iter()
                .map(|layer| stage_blob(store, &mut blobs, layer))
                .collect::<io::Result<Vec<_>>>()?;
            metadata.push(json!({"Config": config, "RepoTags": tags, "Layers": layers}));
        }
        Ok(Self {
            manifest: serde_json::to_vec(&metadata).map_err(io::Error::other)?,
            blobs,
        })
    }

    pub fn write(self, output: impl Write) -> io::Result<()> {
        let mut archive = Builder::new(output);
        archive.append_data(
            &mut header(self.manifest.len() as u64),
            "manifest.json",
            self.manifest.as_slice(),
        )?;
        for (name, blob) in self.blobs {
            let mut source = File::open(blob.source)?.take(blob.size);
            archive.append_data(&mut header(blob.size), name, &mut source)?;
            if source.limit() != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "image blob shrank while exporting",
                ));
            }
        }
        archive.into_inner()?.flush()
    }
}

fn stage_blob(
    store: &BlobStore,
    blobs: &mut BTreeMap<String, Blob>,
    descriptor: &OciDescriptor,
) -> io::Result<String> {
    let source = store.path(&descriptor.digest)?;
    let name = format!("blobs/{}", descriptor.digest.replace(':', "/"));
    let size = u64::try_from(descriptor.size).map_err(io::Error::other)?;
    let metadata = fs::metadata(&source)?;
    if !metadata.is_file() || metadata.len() != size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cached image blob size mismatch",
        ));
    }
    blobs.entry(name.clone()).or_insert(Blob { source, size });
    Ok(name)
}

fn header(size: u64) -> Header {
    let mut header = Header::new_gnu();
    header.set_mode(0o644);
    header.set_size(size);
    header
}
