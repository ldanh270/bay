use super::{
    find, inventory, manifest_reference_matches, named_reference_matches, reference_name,
    repository,
};
use crate::{EngineState, error};
use axum::body::{Body, Bytes};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::stream;
use rdocker_images::archive::Export;
use rdocker_state::ImageRecord;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufWriter, Write};
use tokio::sync::mpsc;

pub async fn save(
    State(state): State<EngineState>,
    Query(query): Query<Vec<(String, String)>>,
) -> Response {
    let names = query
        .into_iter()
        .filter_map(|(key, value)| (key == "names").then_some(value))
        .collect();
    save_names(state, names).await
}

pub(super) async fn save_names(state: EngineState, names: Vec<String>) -> Response {
    if names.is_empty() || names.iter().any(|name| name.is_empty()) {
        return error(StatusCode::BAD_REQUEST, "image names are required");
    }
    let archive = tokio::task::spawn_blocking(move || prepare(&state, &names)).await;
    let archive = match archive {
        Ok(Ok(archive)) => archive,
        Ok(Err((status, message))) => return error(status, &message),
        Err(_) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "image export interrupted",
            );
        }
    };
    let (sender, receiver) = mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        if let Err(failure) =
            archive.write(BufWriter::with_capacity(64 * 1024, StreamWriter(&sender)))
        {
            let _ = sender.blocking_send(Err(failure));
        }
    });
    let body = stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|chunk| (chunk, receiver))
    });
    (
        [("content-type", "application/x-tar")],
        Body::from_stream(body),
    )
        .into_response()
}

struct Selected<'a> {
    image: &'a ImageRecord,
    tags: BTreeSet<&'a str>,
}

fn prepare(state: &EngineState, names: &[String]) -> Result<Export, (StatusCode, String)> {
    let inventory = inventory(&state.store)
        .map_err(|message| (StatusCode::INTERNAL_SERVER_ERROR, message.to_owned()))?;
    let mut selection = BTreeMap::new();
    for name in names {
        let name = reference_name(name);
        let by_repository = !name.contains('@') && repository(name) == name;
        let mut repository_matches = inventory
            .values()
            .flatten()
            .filter(|image| {
                let reference = reference_name(&image.reference);
                by_repository && repository(reference) == name
            })
            .peekable();
        if repository_matches.peek().is_some() {
            for image in repository_matches {
                select(&mut selection, image, true);
            }
        } else {
            let group = find(&inventory, name)
                .ok_or_else(|| (StatusCode::NOT_FOUND, format!("No such image: {name}")))?;
            if let Some(tagged) = group
                .iter()
                .find(|image| named_reference_matches(image, name))
            {
                select(&mut selection, tagged, true);
            } else {
                let image = group
                    .iter()
                    .find(|image| manifest_reference_matches(image, name))
                    .unwrap_or(&group[0]);
                select(&mut selection, image, false);
            }
        }
    }
    Export::prepare(
        &state.blobs,
        selection.into_values().map(|entry| {
            (
                entry.image.manifest_json.as_str(),
                entry.tags.into_iter().collect(),
            )
        }),
    )
    .map_err(|failure| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("unable to export image: {failure}"),
        )
    })
}

fn select<'a>(selection: &mut BTreeMap<&'a str, Selected<'a>>, image: &'a ImageRecord, tag: bool) {
    let selected = selection.entry(&image.id).or_insert_with(|| Selected {
        image,
        tags: BTreeSet::new(),
    });
    let reference = reference_name(&image.reference);
    if tag && !reference.contains('@') {
        selected.tags.insert(reference);
    }
}

struct StreamWriter<'a>(&'a mpsc::Sender<io::Result<Bytes>>);

impl Write for StreamWriter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let chunk = &data[..data.len().min(64 * 1024)];
        self.0
            .blocking_send(Ok(Bytes::copy_from_slice(chunk)))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "image export cancelled"))?;
        Ok(chunk.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
