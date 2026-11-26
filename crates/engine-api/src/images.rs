use crate::{EngineState, error};
use axum::Json;
use axum::extract::{Path, Query, State, rejection::QueryRejection};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use oci_spec::distribution::Reference;
use rdocker_state::{ImageRecord, Store};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[cfg(target_os = "linux")]
mod export;
#[cfg(target_os = "linux")]
pub use export::save;

pub async fn list(State(state): State<EngineState>) -> Response {
    let inventory = match inventory(&state.store) {
        Ok(inventory) => inventory,
        Err(message) => return error(StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    let images: Vec<_> = inventory
        .values()
        .map(|records| {
            let image = &records[0];
            let (tags, digests) = names(records);
            let config: Value = serde_json::from_str(&image.config_json).unwrap_or(Value::Null);
            let created = config["created"]
                .as_str()
                .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
                .map_or(0, |date| date.timestamp());
            json!({ "Id": image.id, "RepoTags": tags, "RepoDigests": digests,
                 "Created": created, "Size": image.size, "SharedSize": -1,
                 "Containers": -1, "Labels": config["config"]["Labels"] })
        })
        .collect();
    Json(images).into_response()
}

pub async fn inspect(State(state): State<EngineState>, Path(path): Path<String>) -> Response {
    #[cfg(target_os = "linux")]
    if let Some(name) = path.strip_suffix("/get") {
        return export::save_names(state, vec![name.to_owned()]).await;
    }
    let Some(name) = path.strip_suffix("/json") else {
        return error(StatusCode::NOT_FOUND, "page not found");
    };
    let inventory = match inventory(&state.store) {
        Ok(inventory) => inventory,
        Err(message) => return error(StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    let Some(records) = find(&inventory, name) else {
        return error(StatusCode::NOT_FOUND, &format!("No such image: {name}"));
    };
    let image = &records[0];
    let (tags, digests) = names(records);
    let Ok(config): Result<Value, _> = serde_json::from_str(&image.config_json) else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "stored image configuration is invalid",
        );
    };
    Json(json!({ "Id": image.id, "RepoTags": tags, "RepoDigests": digests,
                 "Created": config["created"], "Architecture": config["architecture"], "Os": config["os"],
                 "Config": config["config"], "Size": image.size,
                 "RootFS": {"Type": config["rootfs"]["type"], "Layers": config["rootfs"]["diff_ids"]} })).into_response()
}

#[derive(Deserialize)]
pub struct TagOptions {
    repo: String,
    #[serde(default)]
    tag: String,
}

pub async fn tag(
    State(state): State<EngineState>,
    Path(path): Path<String>,
    options: Result<Query<TagOptions>, QueryRejection>,
) -> Response {
    let Some(name) = path.strip_suffix("/tag") else {
        return error(StatusCode::NOT_FOUND, "page not found");
    };
    let Ok(Query(options)) = options else {
        return error(StatusCode::BAD_REQUEST, "invalid image tag options");
    };
    let Ok(repository) = options.repo.parse::<Reference>() else {
        return error(StatusCode::BAD_REQUEST, "invalid image repository");
    };
    let tag = if options.tag.is_empty() {
        repository.tag().unwrap_or("latest")
    } else {
        &options.tag
    };
    let Ok(reference) = format!(
        "{}/{}:{tag}",
        repository.registry(),
        repository.repository()
    )
    .parse::<Reference>() else {
        return error(StatusCode::BAD_REQUEST, "invalid image tag");
    };
    if reference.digest().is_some() {
        return error(StatusCode::BAD_REQUEST, "image tag cannot contain a digest");
    }
    let inventory = match inventory(&state.store) {
        Ok(inventory) => inventory,
        Err(message) => return error(StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    let Some(images) = find(&inventory, name) else {
        return error(StatusCode::NOT_FOUND, &format!("No such image: {name}"));
    };
    let mut record = images[0].clone();
    record.reference = reference.whole();
    match state.store.tag_image(&record) {
        Ok(()) => StatusCode::CREATED.into_response(),
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "unable to store image reference",
        ),
    }
}

#[derive(Deserialize)]
pub struct RemoveOptions {
    #[serde(default)]
    force: String,
}

pub async fn remove(
    State(state): State<EngineState>,
    Path(name): Path<String>,
    options: Result<Query<RemoveOptions>, QueryRejection>,
) -> Response {
    let Ok(Query(options)) = options else {
        return error(StatusCode::BAD_REQUEST, "invalid image remove options");
    };
    let inventory = match inventory(&state.store) {
        Ok(inventory) => inventory,
        Err(message) => return error(StatusCode::INTERNAL_SERVER_ERROR, message),
    };
    let Some(images) = find(&inventory, &name) else {
        return error(StatusCode::NOT_FOUND, &format!("No such image: {name}"));
    };
    let records: Vec<_> = if id_matches(&images[0], &name) {
        if images.len() > 1 && !matches!(options.force.as_str(), "true" | "1") {
            return error(StatusCode::CONFLICT, "image is referenced by multiple tags");
        }
        images.iter().collect()
    } else {
        images
            .iter()
            .filter(|image| named_reference_matches(image, &name))
            .collect()
    };
    if records.is_empty() {
        return error(
            StatusCode::NOT_FOUND,
            &format!("No such image reference: {name}"),
        );
    }
    match state.store.untag_images(&records) {
        Ok(true) => {}
        Ok(false) => {
            return error(
                StatusCode::CONFLICT,
                "image references changed during removal",
            );
        }
        Err(_) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to remove image reference",
            );
        }
    }
    let mut deleted: Vec<_> = records
        .iter()
        .map(|image| json!({ "Untagged": reference_name(&image.reference) }))
        .collect();
    if records.len() == images.len() {
        deleted.push(json!({ "Deleted": images[0].id }));
    }
    Json(deleted).into_response()
}

fn find<'a>(
    inventory: &'a BTreeMap<String, Vec<ImageRecord>>,
    name: &str,
) -> Option<&'a [ImageRecord]> {
    let mut matches = inventory.values().filter(|group| {
        group.iter().any(|image| {
            id_matches(image, name)
                || named_reference_matches(image, name)
                || manifest_reference_matches(image, name)
        })
    });
    let found = matches.next()?;
    matches.next().is_none().then_some(found.as_slice())
}

fn id_matches(image: &ImageRecord, name: &str) -> bool {
    if image.id == name {
        return true;
    }
    let id = image.id.strip_prefix("sha256:").unwrap_or(&image.id);
    name.len() >= 12 && id.starts_with(name)
}

fn named_reference_matches(image: &ImageRecord, name: &str) -> bool {
    let name = reference_name(name);
    let reference = reference_name(&image.reference);
    name == reference || reference.strip_suffix(":latest") == Some(name)
}

fn manifest_reference_matches(image: &ImageRecord, name: &str) -> bool {
    let (name_repository, digest) = match reference_name(name).split_once('@') {
        Some(parts) => parts,
        None => return false,
    };
    let image_repository = repository(reference_name(&image.reference));
    name_repository == image_repository && digest == image.manifest_digest
}

fn inventory(store: &Store) -> Result<BTreeMap<String, Vec<ImageRecord>>, &'static str> {
    let mut grouped: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for record in store.images().map_err(|_| "image inventory unavailable")? {
        grouped.entry(record.id.clone()).or_default().push(record);
    }
    Ok(grouped)
}

#[cfg(target_os = "linux")]
pub(crate) fn resolve(store: &Store, name: &str) -> Result<Option<ImageRecord>, &'static str> {
    let images = inventory(store)?;
    Ok(find(&images, name).map(|group| group[0].clone()))
}

fn names(records: &[ImageRecord]) -> (Vec<&str>, Vec<String>) {
    let mut tags = Vec::new();
    let mut digests = Vec::new();
    for record in records {
        let reference = reference_name(&record.reference);
        if !reference.contains('@') {
            tags.push(reference);
        }
        digests.push(format!(
            "{}@{}",
            repository(reference),
            record.manifest_digest
        ));
    }
    digests.sort_unstable();
    digests.dedup();
    (tags, digests)
}

fn repository(reference: &str) -> &str {
    if let Some((repository, _)) = reference.split_once('@') {
        return repository;
    }
    let last_component = reference.rfind('/').map_or(0, |slash| slash + 1);
    reference[last_component..]
        .rfind(':')
        .map_or(reference, |colon| &reference[..last_component + colon])
}

fn reference_name(reference: &str) -> &str {
    reference
        .strip_prefix("docker.io/library/")
        .or_else(|| reference.strip_prefix("docker.io/"))
        .unwrap_or(reference)
}

#[cfg(target_os = "linux")]
pub use linux::pull;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use axum::http::HeaderMap;
    use base64::{Engine as _, engine::general_purpose};
    use rdocker_images::registry::{self, RegistryAuth};

    #[derive(Deserialize)]
    pub struct PullOptions {
        #[serde(rename = "fromImage", default)]
        from_image: String,
        #[serde(default)]
        tag: String,
        #[serde(default)]
        platform: String,
    }

    pub async fn pull(
        State(state): State<EngineState>,
        headers: HeaderMap,
        options: Result<Query<PullOptions>, axum::extract::rejection::QueryRejection>,
    ) -> Response {
        let Ok(Query(options)) = options else {
            return error(StatusCode::BAD_REQUEST, "invalid image pull options");
        };
        if options.from_image.is_empty() {
            return error(StatusCode::BAD_REQUEST, "fromImage is required");
        }
        let Ok(mut reference) = options.from_image.parse::<Reference>() else {
            return error(StatusCode::BAD_REQUEST, "invalid image reference");
        };
        if !options.tag.is_empty() {
            let separator = if options.tag.contains(':') { '@' } else { ':' };
            let name = format!(
                "{}/{}{separator}{}",
                reference.registry(),
                reference.repository(),
                options.tag
            );
            let Ok(parsed) = name.parse() else {
                return error(StatusCode::BAD_REQUEST, "invalid image tag or digest");
            };
            reference = parsed;
        }
        if !options.platform.is_empty()
            && options.platform != format!("linux/{}", crate::architecture())
        {
            return error(StatusCode::BAD_REQUEST, "requested platform is unsupported");
        }
        let auth = match auth(&headers) {
            Ok(auth) => auth,
            Err((status, message)) => return error(status, message),
        };
        let pulled = match registry::pull(&state.blobs, &reference.whole(), &auth).await {
            Ok(image) => image,
            Err(failure) => {
                return error(
                    StatusCode::BAD_GATEWAY,
                    &format!("image pull failed: {failure}"),
                );
            }
        };
        let record = ImageRecord {
            reference: pulled.reference,
            id: pulled.id,
            manifest_digest: pulled.manifest_digest,
            config_json: pulled.config_json,
            manifest_json: pulled.manifest_json,
            size: pulled.size,
        };
        if state.store.tag_image(&record).is_err() {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to store image reference",
            );
        }
        let digest = json!({"status": format!("Digest: {}", record.manifest_digest)});
        let status = json!({"status": format!("Status: Downloaded image for {}", reference_name(&record.reference))});
        (
            [("content-type", "application/json")],
            format!("{digest}\n{status}\n"),
        )
            .into_response()
    }

    fn auth(headers: &HeaderMap) -> Result<RegistryAuth, (StatusCode, &'static str)> {
        let Some(header) = headers
            .get("x-registry-auth")
            .filter(|header| !header.is_empty())
        else {
            return Ok(RegistryAuth::Anonymous);
        };
        let bad_auth = (StatusCode::BAD_REQUEST, "invalid registry authentication");
        let decoded = general_purpose::URL_SAFE
            .decode(header.as_bytes())
            .or_else(|_| general_purpose::URL_SAFE_NO_PAD.decode(header.as_bytes()))
            .map_err(|_| bad_auth)?;
        let auth: Value = serde_json::from_slice(&decoded).map_err(|_| bad_auth)?;
        if let Some(token) = auth["registrytoken"]
            .as_str()
            .filter(|token| !token.is_empty())
        {
            return Ok(RegistryAuth::Bearer(token.to_owned()));
        }
        if let Some(username) = auth["username"]
            .as_str()
            .filter(|username| !username.is_empty())
        {
            return Ok(RegistryAuth::Basic(
                username.to_owned(),
                auth["password"].as_str().unwrap_or_default().to_owned(),
            ));
        }
        if auth["identitytoken"]
            .as_str()
            .is_some_and(|token| !token.is_empty())
        {
            return Err((
                StatusCode::NOT_IMPLEMENTED,
                "registry identity-token exchange is unsupported",
            ));
        }
        Ok(RegistryAuth::Anonymous)
    }
}
