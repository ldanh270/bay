use super::{container, runtime};
use crate::{EngineState, error};
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::{Stream, StreamExt, stream};
use hyper_util::rt::TokioIo;
use rdocker_state::Store;
use serde::Deserialize;
use std::{io, sync::Arc, time::Duration};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub const POLL: Duration = Duration::from_millis(20);
const RAW_STREAM: &str = "application/vnd.docker.raw-stream";

#[derive(Default, Deserialize)]
pub struct Options {
    #[serde(default)]
    stdout: String,
    #[serde(default)]
    stderr: String,
    #[serde(default)]
    stdin: String,
    #[serde(default)]
    follow: String,
    #[serde(default)]
    stream: String,
    #[serde(default)]
    timestamps: String,
    #[serde(default)]
    since: String,
    #[serde(default)]
    until: String,
    #[serde(default)]
    tail: String,
}

pub async fn attach(
    State(state): State<EngineState>,
    Path(name): Path<String>,
    Query(options): Query<Options>,
    mut request: Request,
) -> Response {
    let reader = match reader(&state, &name, enabled(&options.stream), &options).await {
        Ok(reader) => reader,
        Err((status, message)) => return error(status, &message),
    };
    if !request.headers().contains_key(header::UPGRADE) {
        return (
            [(header::CONTENT_TYPE, RAW_STREAM)],
            Body::from_stream(frames(reader)),
        )
            .into_response();
    }
    let upgrade = hyper::upgrade::on(&mut request);
    tokio::spawn(async move {
        if let Ok(stream) = upgrade.await {
            let mut socket = TokioIo::new(stream);
            let frames = frames(reader);
            futures_util::pin_mut!(frames);
            while let Some(Ok(frame)) = frames.next().await {
                if socket.write_all(&frame).await.is_err() {
                    return;
                }
            }
            let _ = socket.shutdown().await;
        }
    });
    upgrade_response()
}

pub(super) fn upgrade_response() -> Response {
    (
        StatusCode::SWITCHING_PROTOCOLS,
        [
            (header::CONNECTION, "Upgrade"),
            (header::UPGRADE, "tcp"),
            (header::CONTENT_TYPE, RAW_STREAM),
        ],
    )
        .into_response()
}

pub async fn logs(
    State(state): State<EngineState>,
    Path(name): Path<String>,
    Query(options): Query<Options>,
) -> Response {
    match reader(&state, &name, enabled(&options.follow), &options).await {
        Ok(reader) => (
            [(header::CONTENT_TYPE, RAW_STREAM)],
            Body::from_stream(frames(reader)),
        )
            .into_response(),
        Err((status, message)) => error(status, &message),
    }
}

async fn reader(
    state: &EngineState,
    name: &str,
    follow: bool,
    options: &Options,
) -> Result<Reader, (StatusCode, String)> {
    if enabled(&options.stdin)
        || enabled(&options.timestamps)
        || !matches!(options.since.as_str(), "" | "0")
        || !matches!(options.until.as_str(), "" | "0")
        || !matches!(options.tail.as_str(), "" | "all")
    {
        return Err((
            StatusCode::NOT_IMPLEMENTED,
            "stdin, timestamps, and log range selection are not supported yet".to_owned(),
        ));
    }
    let runtime = runtime(state)?;
    let record = container(&state.store, name, false)?;
    let file = File::open(runtime.bundle(&record.id).join("stream"))
        .await
        .map_err(|_| {
            (
                StatusCode::NOT_FOUND,
                format!("no log stream for container {name}"),
            )
        })?;
    let both = options.stdout.is_empty() && options.stderr.is_empty();
    Ok(Reader {
        file,
        follow,
        id: record.id,
        last_exit: record.last_exit,
        store: Arc::clone(&state.store),
        stdout: both || enabled(&options.stdout),
        stderr: both || enabled(&options.stderr),
    })
}

pub fn enabled(value: &str) -> bool {
    matches!(value, "1" | "true")
}

struct Reader {
    file: File,
    store: Arc<Store>,
    id: String,
    last_exit: i64,
    follow: bool,
    stdout: bool,
    stderr: bool,
}

fn frames(reader: Reader) -> impl Stream<Item = io::Result<Bytes>> {
    stream::try_unfold(reader, |mut reader| async move {
        let mut terminal_read = false;
        loop {
            let offset = reader.file.stream_position().await?;
            match reader.frame().await {
                Ok((kind, buffer)) => {
                    if (kind == 1 && reader.stdout) || (kind == 2 && reader.stderr) {
                        return Ok(Some((buffer, reader)));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                    if !reader.follow || terminal_read {
                        return Ok(None);
                    }
                    reader.file.seek(io::SeekFrom::Start(offset)).await?;
                    let record = reader
                        .store
                        .container(&reader.id, true)
                        .map_err(io::Error::other)?;
                    terminal_read = record.is_none_or(|record| {
                        record.exit_code.is_some()
                            || record.last_exit > reader.last_exit
                            || record.status == "removed"
                    });
                    if !terminal_read {
                        tokio::time::sleep(POLL).await;
                    }
                }
                Err(error) => return Err(error),
            }
        }
    })
}

impl Reader {
    async fn frame(&mut self) -> io::Result<(u8, Bytes)> {
        let mut header = [0; 8];
        self.file.read_exact(&mut header).await?;
        let size = u32::from_be_bytes(header[4..].try_into().expect("four bytes")) as usize;
        if size > 16 * 1024 || !matches!(header[0], 1 | 2) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid stdout/stderr frame",
            ));
        }
        let mut frame = vec![0; size + header.len()];
        frame[..header.len()].copy_from_slice(&header);
        self.file.read_exact(&mut frame[header.len()..]).await?;
        Ok((header[0], Bytes::from(frame)))
    }
}
