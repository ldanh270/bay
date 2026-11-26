use crate::BlobStore;
use futures_util::TryStreamExt;
use oci_client::{Client, manifest::OciDescriptor};
pub use oci_client::{Reference, secrets::RegistryAuth};
use std::io;
use tokio::io::AsyncWriteExt;

#[derive(Debug)]
pub struct PulledImage {
    pub reference: String,
    pub id: String,
    pub manifest_digest: String,
    pub config_json: String,
    pub manifest_json: String,
    pub size: i64,
}

pub async fn pull(storage: &BlobStore, name: &str, auth: &RegistryAuth) -> io::Result<PulledImage> {
    let reference: Reference = name
        .parse()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    // reqwest's no-provider TLS feature delegates provider selection to the caller.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = Client::default();
    let (manifest, digest, index_digest) = client
        .pull_image_manifest_and_list_digest(&reference, auth)
        .await
        .map_err(io::Error::other)?;

    if !(0..=4 * 1024 * 1024).contains(&manifest.config.size) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "image configuration exceeds size limit",
        ));
    }

    fetch(storage, &client, &reference, &manifest.config).await?;
    let config_json = tokio::fs::read_to_string(storage.path(&manifest.config.digest)?).await?;
    let config: serde_json::Value = serde_json::from_str(&config_json).map_err(io::Error::other)?;
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        arch => arch,
    };
    if config["os"] != "linux" || config["architecture"] != arch {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("image does not target linux/{arch}"),
        ));
    }

    let mut size = manifest.config.size;
    for layer in &manifest.layers {
        size = size
            .checked_add(layer.size)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "image size overflow"))?;
        fetch(storage, &client, &reference, layer).await?;
    }

    Ok(PulledImage {
        reference: reference.whole(),
        id: manifest.config.digest.clone(),
        manifest_digest: index_digest.unwrap_or(digest),
        manifest_json: serde_json::to_string(&manifest).map_err(io::Error::other)?,
        config_json,
        size,
    })
}

async fn fetch(
    storage: &BlobStore,
    client: &Client,
    image: &Reference,
    descriptor: &OciDescriptor,
) -> io::Result<()> {
    let size = u64::try_from(descriptor.size)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "negative OCI blob size"))?;
    let destination = storage.path(&descriptor.digest)?;
    match tokio::fs::metadata(destination).await {
        Ok(metadata) if metadata.is_file() && metadata.len() == size => return Ok(()),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "cached OCI blob size mismatch",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }

    let stage = storage.stage()?;
    let mut file = tokio::fs::File::from_std(stage.reopen()?);
    let mut stream = client
        .pull_blob_stream(image, descriptor)
        .await
        .map_err(io::Error::other)?;
    let mut remaining = size;
    while let Some(chunk) = stream.try_next().await.map_err(io::Error::other)? {
        remaining = remaining.checked_sub(chunk.len() as u64).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "OCI blob exceeds declared size")
        })?;
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);

    let storage = storage.clone();
    let digest = descriptor.digest.clone();
    tokio::task::spawn_blocking(move || storage.commit(&digest, size, stage))
        .await
        .map_err(io::Error::other)??;
    Ok(())
}
