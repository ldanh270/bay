use super::{
    Failure, container, failure, internal, invalid, random_id, respond, runtime, stream,
    unsupported,
};
use crate::EngineState;
use axum::extract::{Path, Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{
    Json,
    body::{Body, Bytes},
};
use hyper_util::rt::TokioIo;
use rdocker_runtime::{Process, ProcessOptions};
use rdocker_state::{ExecRecord, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::os::unix::process::ExitStatusExt;
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::process::Child;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CreateOptions {
    cmd: Vec<String>,
    env: Option<Vec<String>>,
    working_dir: Option<String>,
    user: Option<String>,
    #[serde(default)]
    attach_stdin: bool,
    #[serde(default)]
    attach_stdout: bool,
    #[serde(default)]
    attach_stderr: bool,
    #[serde(default)]
    privileged: bool,
    #[serde(default)]
    tty: bool,
}

#[derive(Deserialize, Serialize)]
struct ExecConfig {
    process: Value,
    stdout: bool,
    stderr: bool,
}

pub async fn create(
    State(state): State<EngineState>,
    Path(name): Path<String>,
    Json(options): Json<CreateOptions>,
) -> Response {
    match prepare(&state, &name, options).await {
        Ok(id) => (StatusCode::CREATED, Json(json!({"Id": id}))).into_response(),
        Err(error) => respond(error),
    }
}

async fn prepare(
    state: &EngineState,
    name: &str,
    options: CreateOptions,
) -> Result<String, Failure> {
    if options.attach_stdin || options.tty || options.privileged {
        return Err(unsupported(
            "exec stdin, TTY and privileged mode are not supported yet",
        ));
    }
    let record = container(&state.store, name, false)?;
    if record.status != "running" {
        return Err(failure(StatusCode::CONFLICT, "container is not running"));
    }
    let bundle_dir = runtime(state)?.bundle(&record.id);
    let bundle = tokio::fs::read(bundle_dir.join("config.json"))
        .await
        .map_err(|_| internal("unable to read container OCI bundle"))?;
    let bundle: Value =
        serde_json::from_slice(&bundle).map_err(|_| internal("invalid OCI bundle"))?;
    let mut process = bundle["process"].clone();
    if let Some(user) = options.user.as_deref().filter(|user| !user.is_empty()) {
        let (max_uid, max_gid) =
            rdocker_runtime::bundle::current_uid_gid_bounds().unwrap_or((0, 0));
        let (uid, gid) = rdocker_runtime::bundle::resolve_user(
            &bundle_dir.join("rootfs"),
            user,
            max_uid,
            max_gid,
        )
        .map_err(|error| unsupported(error.to_string()))?;
        process["user"] = json!({ "uid": uid, "gid": gid });
        if uid != 0 {
            process["capabilities"]["effective"] = json!([]);
            process["capabilities"]["permitted"] = json!([]);
        }
    }
    let base = ProcessOptions {
        env: serde_json::from_value(process["env"].clone())
            .map_err(|_| internal("invalid OCI environment"))?,
        working_dir: process["cwd"].as_str().map(str::to_owned),
        ..Default::default()
    };
    let process_options = Process::resolve(
        base,
        ProcessOptions {
            cmd: Some(options.cmd),
            env: options.env,
            working_dir: options.working_dir,
            ..Default::default()
        },
    )
    .map_err(|error| invalid(error.to_string()))?;
    process["args"] = json!(process_options.args);
    process["env"] = json!(process_options.env);
    process["cwd"] = json!(process_options.cwd);
    let config = serde_json::to_string(&ExecConfig {
        process,
        stdout: options.attach_stdout,
        stderr: options.attach_stderr,
    })
    .map_err(|_| internal("unable to encode exec configuration"))?;
    let id = random_id().map_err(|_| internal("unable to generate an exec ID"))?;
    if state
        .store
        .create_exec(&id, &record.id, &config)
        .map_err(|_| internal("unable to store exec configuration"))?
    {
        Ok(id)
    } else {
        Err(failure(StatusCode::CONFLICT, "container is not running"))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StartOptions {
    #[serde(default)]
    detach: bool,
    #[serde(default)]
    tty: bool,
}

pub async fn start(
    State(state): State<EngineState>,
    Path(id): Path<String>,
    mut request: Request,
) -> Response {
    let upgrade = request
        .headers()
        .contains_key(header::UPGRADE)
        .then(|| hyper::upgrade::on(&mut request));
    let body = match axum::body::to_bytes(request.into_body(), 16 * 1024).await {
        Ok(body) => body,
        Err(_) => return respond(invalid("invalid exec start options")),
    };
    let Ok(options) = serde_json::from_slice::<StartOptions>(&body) else {
        return respond(invalid("invalid exec start options"));
    };
    if options.tty {
        return respond(unsupported("exec TTY is not supported yet"));
    }
    let (child, config, file) = match spawn(&state, &id).await {
        Ok(process) => process,
        Err(error) => return respond(error),
    };
    let store = state.store;
    if !options.detach && upgrade.is_none() {
        let (write, read) = tokio::io::duplex(16 * 1024);
        tokio::spawn(drive(store, id, child, Some(write), config, file));
        let chunks = futures_util::stream::try_unfold(read, |mut read| async move {
            let mut buffer = vec![0; 16 * 1024];
            let len = read.read(&mut buffer).await?;
            buffer.truncate(len);
            Ok::<_, std::io::Error>((len != 0).then_some((Bytes::from(buffer), read)))
        });
        return (
            [(header::CONTENT_TYPE, "application/vnd.docker.raw-stream")],
            Body::from_stream(chunks),
        )
            .into_response();
    }
    tokio::spawn(async move {
        let socket = if !options.detach {
            match upgrade {
                Some(upgrade) => tokio::time::timeout(Duration::from_secs(5), upgrade)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .map(TokioIo::new),
                None => None,
            }
        } else {
            None
        };
        drive(store, id, child, socket, config, file).await;
    });
    if options.detach {
        StatusCode::OK.into_response()
    } else {
        stream::upgrade_response()
    }
}

async fn spawn(
    state: &EngineState,
    id: &str,
) -> Result<(Child, ExecConfig, tempfile::NamedTempFile), Failure> {
    let runtime = runtime(state)?;
    let record = record(&state.store, id)?;
    let config: ExecConfig = serde_json::from_str(&record.config)
        .map_err(|_| internal("invalid stored exec configuration"))?;
    let mut file = tempfile::NamedTempFile::new_in(runtime.bundle(&record.container_id))
        .map_err(|_| internal("unable to stage exec process configuration"))?;
    serde_json::to_writer(&mut file, &config.process)
        .map_err(|_| internal("unable to write exec process configuration"))?;
    let mut command = runtime
        .exec_command(&state.store, &record.container_id)
        .await
        .map_err(|error| internal(format!("unable to prepare OCI exec: {error}")))?;
    if !state
        .store
        .claim_exec(id)
        .map_err(|_| internal("unable to claim exec start"))?
    {
        return Err(failure(
            StatusCode::CONFLICT,
            "exec has already started or its container stopped",
        ));
    }
    match command
        .arg("exec")
        .arg("--process")
        .arg(file.path())
        .arg(&record.container_id)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => Ok((child, config, file)),
        Err(error) => {
            let _ = state.store.finish_exec(id, 125);
            Err(internal(format!("unable to start OCI exec: {error}")))
        }
    }
}

async fn drive(
    store: Arc<Store>,
    id: String,
    mut child: Child,
    mut socket: Option<impl AsyncWrite + Unpin>,
    config: ExecConfig,
    _process_file: tempfile::NamedTempFile,
) {
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let mut stdout_buffer = vec![0; 16 * 1024];
    let mut stderr_buffer = vec![0; 16 * 1024];
    let mut open = (true, true);
    while open.0 || open.1 {
        let (kind, count, buffer, attach) = tokio::select! {
            result = stdout.read(&mut stdout_buffer), if open.0 => (1, result, &stdout_buffer, config.stdout),
            result = stderr.read(&mut stderr_buffer), if open.1 => (2, result, &stderr_buffer, config.stderr),
        };
        match count {
            Ok(0) => {
                if kind == 1 {
                    open.0 = false;
                } else {
                    open.1 = false;
                }
            }
            Ok(count) if attach => {
                if let Some(sink) = socket.as_mut() {
                    let mut header = [kind, 0, 0, 0, 0, 0, 0, 0];
                    header[4..].copy_from_slice(&(count as u32).to_be_bytes());
                    if sink.write_all(&header).await.is_err()
                        || sink.write_all(&buffer[..count]).await.is_err()
                    {
                        socket = None;
                    }
                }
            }
            Ok(_) => {}
            Err(_) => {
                let _ = child.kill().await;
                break;
            }
        }
    }
    let code = child.wait().await.map_or(125, |status| {
        i64::from(
            status
                .code()
                .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
        )
    });
    if let Err(error) = store.finish_exec(&id, code) {
        eprintln!("rdockerd: unable to save exec {id} exit status: {error}");
    }
    if let Some(sink) = socket.as_mut() {
        let _ = sink.shutdown().await;
    }
}

pub async fn inspect(State(state): State<EngineState>, Path(id): Path<String>) -> Response {
    match record(&state.store, &id) {
        Ok(record) => Json(json!({"ID": record.id, "ContainerID": record.container_id, "Running": record.status == "running", "ExitCode": record.exit_code})).into_response(),
        Err(error) => respond(error),
    }
}

fn record(store: &Store, id: &str) -> Result<ExecRecord, Failure> {
    store
        .exec(id)
        .map_err(|_| internal("unable to read exec configuration"))?
        .ok_or_else(|| {
            failure(
                StatusCode::NOT_FOUND,
                format!("No such exec instance: {id}"),
            )
        })
}
