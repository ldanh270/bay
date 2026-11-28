mod exec;
mod filters;
mod health;
mod mounts;
mod names;
mod networks;
mod runtime;
mod stream;

use crate::{EngineState, error, images};
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State, rejection::JsonRejection};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use filters::ListFilters;
use futures_util::{StreamExt, stream as futures_stream};
use rdocker_runtime::{Process, ProcessOptions};
use rdocker_state::{ContainerRecord, Store};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{convert::Infallible, io, sync::Arc, time::Duration};

pub use networks::{run_gateway, run_hook};
pub use runtime::{Runtime, monitor};
type Failure = (StatusCode, String);

pub(crate) fn routes() -> Router<EngineState> {
    Router::new()
        .route("/containers/create", post(create))
        .route("/containers/json", get(list))
        .route("/containers/{name}/json", get(inspect))
        .route("/containers/{name}/start", post(start))
        .route("/containers/{name}/wait", post(wait))
        .route("/containers/{name}/attach", post(stream::attach))
        .route("/containers/{name}/logs", get(stream::logs))
        .route("/containers/{name}/kill", post(kill))
        .route("/containers/{name}/stop", post(stop))
        .route("/containers/{name}/restart", post(restart))
        .route("/containers/{name}/rename", post(names::rename))
        .route("/containers/{name}/exec", post(exec::create))
        .route("/exec/{id}/start", post(exec::start))
        .route("/exec/{id}/json", get(exec::inspect))
        .route("/containers/{name}", delete(remove))
        .merge(networks::routes())
}

fn failure(status: StatusCode, message: impl Into<String>) -> Failure {
    (status, message.into())
}

fn respond((status, message): Failure) -> Response {
    error(status, &message)
}

fn internal(message: impl Into<String>) -> Failure {
    failure(StatusCode::INTERNAL_SERVER_ERROR, message)
}

fn invalid(message: impl Into<String>) -> Failure {
    failure(StatusCode::BAD_REQUEST, message)
}

fn unsupported(message: impl Into<String>) -> Failure {
    failure(StatusCode::NOT_IMPLEMENTED, message)
}

fn runtime(state: &EngineState) -> Result<&Runtime, Failure> {
    state
        .runtime
        .as_ref()
        .ok_or_else(|| unsupported("OCI runtime unavailable"))
}

fn container(store: &Store, name: &str, include_removed: bool) -> Result<ContainerRecord, Failure> {
    store
        .container(name, include_removed)
        .map_err(|_| internal("unable to read container metadata"))?
        .ok_or_else(|| failure(StatusCode::NOT_FOUND, format!("No such container: {name}")))
}

#[derive(Deserialize)]
struct CreateOptions {
    name: Option<String>,
    platform: Option<String>,
}

async fn create(
    State(state): State<EngineState>,
    Query(options): Query<CreateOptions>,
    payload: Result<Json<Value>, JsonRejection>,
) -> Response {
    let runtime = match runtime(&state) {
        Ok(value) => value.clone(),
        Err(error) => return respond(error),
    };
    let Json(mut config) = match payload {
        Ok(value) => value,
        Err(_) => return respond(invalid("invalid container configuration")),
    };
    let image_name = match config["Image"].as_str().filter(|image| !image.is_empty()) {
        Some(image) => image,
        None => return respond(invalid("Image is required")),
    };
    let image = match images::resolve(&state.store, image_name) {
        Ok(Some(image)) => image,
        Ok(None) => {
            return respond(failure(
                StatusCode::NOT_FOUND,
                format!("No such image: {image_name}"),
            ));
        }
        Err(message) => return respond(internal(message)),
    };
    if config["Healthcheck"].is_null()
        && let Ok(spec) = serde_json::from_str::<Value>(&image.config_json)
        && !spec["config"]["Healthcheck"].is_null()
    {
        config["Healthcheck"] = spec["config"]["Healthcheck"].clone();
    }
    if let Err(error) = validate_profile(&config, options.platform.as_deref()) {
        return respond(error);
    }
    let network = match networks::RequestedNetwork::resolve(&config) {
        Ok(network) => network,
        Err(error) => return respond(error),
    };
    let id = match random_id() {
        Ok(id) => id,
        Err(_) => return respond(internal("unable to generate container ID")),
    };
    let name = options
        .name
        .unwrap_or_else(|| format!("rdocker-{}", &id[..12]));
    if !names::valid(&name) {
        return respond(invalid("invalid container name"));
    }
    let read_only = config["HostConfig"]["ReadonlyRootfs"].as_bool() == Some(true);
    let process = match resolve_process(&image.config_json, config.clone()) {
        Ok(process) => process,
        Err(error) => return respond(error),
    };

    match tokio::task::spawn_blocking(move || {
        let reserved = state
            .store
            .reserve_container(&id, &name, &image.id, &config.to_string())
            .map_err(|_| internal("unable to reserve container name"))?;
        if !reserved {
            return Err(failure(
                StatusCode::CONFLICT,
                format!("container name {name} is already in use"),
            ));
        }
        let prepared = (|| {
            let root = runtime.volume_root();
            let host = &config["HostConfig"];
            let mounts = mounts::resolve(host, &root, &state.store).map_err(invalid)?;
            let endpoint = network
                .map(|network| network.attach(&state.store, &id))
                .transpose()?;
            let security = rdocker_runtime::bundle::SecurityOptions {
                cap_drop: host["CapDrop"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                no_new_privileges: host["SecurityOpt"].as_array().is_some_and(|options| {
                    options.iter().any(|option| {
                        matches!(
                            option.as_str(),
                            Some("no-new-privileges" | "no-new-privileges=true")
                        )
                    })
                }),
            };
            runtime
                .prepare(
                    &id,
                    &state.blobs,
                    &image,
                    &process,
                    read_only,
                    &mounts,
                    endpoint.as_ref(),
                    &security,
                )
                .and_then(|()| mounts::populate(host, &root, &runtime.bundle(&id).join("rootfs")))
                .map_err(|error| {
                    failure(
                        if error.kind() == io::ErrorKind::InvalidInput {
                            StatusCode::BAD_REQUEST
                        } else {
                            StatusCode::INTERNAL_SERVER_ERROR
                        },
                        format!("unable to prepare OCI bundle: {error}"),
                    )
                })?;
            state
                .store
                .publish_container(&id)
                .map_err(|_| internal("unable to publish container"))
        })();
        if let Err(error) = prepared {
            let _ = runtime.clear(&id);
            let _ = state.store.release_reservation(&id);
            return Err(error);
        }
        Ok(id)
    })
    .await
    {
        Ok(Ok(id)) => {
            (StatusCode::CREATED, Json(json!({"Id": id, "Warnings": []}))).into_response()
        }
        Ok(Err(error)) => respond(error),
        Err(_) => respond(internal("container preparation interrupted")),
    }
}

fn random_id() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn resolve_process(image: &str, config: Value) -> Result<Process, Failure> {
    let image: Value =
        serde_json::from_str(image).map_err(|_| internal("invalid stored image configuration"))?;
    let image_config = image
        .get("config")
        .filter(|config| !config.is_null())
        .cloned()
        .map(serde_json::from_value::<ProcessOptions>)
        .transpose()
        .map_err(|_| internal("invalid image process configuration"))?
        .unwrap_or_default();
    let overrides = serde_json::from_value(config)
        .map_err(|_| invalid("invalid container process configuration"))?;
    let mut process =
        Process::resolve(image_config, overrides).map_err(|error| invalid(error.to_string()))?;
    if !process.env.iter().any(|entry| entry.starts_with("PATH=")) {
        process.env.insert(
            0,
            "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".to_owned(),
        );
    }
    Ok(process)
}

fn validate_profile(config: &Value, platform: Option<&str>) -> Result<(), Failure> {
    if platform.is_some_and(|platform| platform != format!("linux/{}", crate::architecture())) {
        return Err(unsupported("only the native Linux platform is supported"));
    }
    if ["Tty", "OpenStdin", "AttachStdin"]
        .iter()
        .any(|key| config[key].as_bool() == Some(true))
    {
        return Err(unsupported("TTY and stdin are not supported yet"));
    }
    health::parse(&config["Healthcheck"]).map_err(invalid)?;
    let host = &config["HostConfig"];
    for flag in ["Privileged", "PublishAllPorts", "Init"] {
        if host[flag].as_bool() == Some(true) {
            return Err(unsupported(format!("{flag} is not supported yet")));
        }
    }
    for field in [
        "VolumesFrom",
        "Links",
        "CapAdd",
        "Devices",
        "DeviceRequests",
        "DeviceCgroupRules",
        "Sysctls",
        "Ulimits",
        "ExtraHosts",
        "Dns",
        "DnsOptions",
        "DnsSearch",
        "Tmpfs",
    ] {
        if host[field]
            .as_array()
            .is_some_and(|value| !value.is_empty())
            || host[field]
                .as_object()
                .is_some_and(|value| !value.is_empty())
        {
            return Err(unsupported(format!("{field} is not supported yet")));
        }
    }
    for field in [
        "Memory",
        "MemorySwap",
        "MemoryReservation",
        "NanoCpus",
        "CpuShares",
        "CpuQuota",
        "CpuPeriod",
        "PidsLimit",
        "BlkioWeight",
    ] {
        if host[field].as_i64().is_some_and(|value| value != 0) {
            return Err(unsupported(format!("{field} is not supported yet")));
        }
    }
    for field in [
        "PidMode",
        "UTSMode",
        "UsernsMode",
        "CgroupParent",
        "CpusetCpus",
        "CpusetMems",
        "Runtime",
    ] {
        if host[field].as_str().is_some_and(|value| !value.is_empty()) {
            return Err(unsupported(format!("{field} is not supported yet")));
        }
    }
    if host["IpcMode"]
        .as_str()
        .is_some_and(|mode| !matches!(mode, "" | "private"))
        || host["CgroupnsMode"].as_str() == Some("host")
        || host["SecurityOpt"].as_array().is_some_and(|options| {
            options.iter().any(|option| {
                !matches!(
                    option.as_str(),
                    Some(
                        "no-new-privileges" | "no-new-privileges=true" | "no-new-privileges=false"
                    )
                )
            })
        })
    {
        return Err(unsupported(
            "this namespace or security option is not supported yet",
        ));
    }
    let restart = RestartPolicy::parse(&host["RestartPolicy"]).map_err(invalid)?;
    if host["AutoRemove"].as_bool() == Some(true) && restart.enabled() {
        return Err(invalid("Restart policy cannot be used with AutoRemove"));
    }
    Ok(())
}

pub(super) struct RestartPolicy {
    pub name: String,
    pub max_retries: u64,
}

impl RestartPolicy {
    pub(super) fn parse(value: &Value) -> Result<Self, String> {
        if value.is_null() {
            return Ok(Self {
                name: String::new(),
                max_retries: 0,
            });
        }
        let name = value["Name"].as_str().unwrap_or_default();
        if !matches!(name, "" | "no" | "always" | "unless-stopped" | "on-failure") {
            return Err(format!("invalid restart policy: {name}"));
        }
        let max_retries = match &value["MaximumRetryCount"] {
            Value::Null => 0,
            Value::Number(number) => number
                .as_u64()
                .ok_or_else(|| "invalid restart policy MaximumRetryCount".to_owned())?,
            _ => return Err("invalid restart policy MaximumRetryCount".to_owned()),
        };
        if max_retries > 0 && name != "on-failure" {
            return Err("maximum retry count can only be used with on-failure".to_owned());
        }
        Ok(Self {
            name: name.to_owned(),
            max_retries,
        })
    }

    pub(super) fn enabled(&self) -> bool {
        !matches!(self.name.as_str(), "" | "no")
    }

    pub(super) fn should_restart(&self, exit_code: i64, restart_count: i64) -> bool {
        match self.name.as_str() {
            "always" | "unless-stopped" => true,
            "on-failure" => {
                exit_code != 0
                    && (self.max_retries == 0 || (restart_count.max(0) as u64) < self.max_retries)
            }
            _ => false,
        }
    }
}

async fn start(State(state): State<EngineState>, Path(name): Path<String>) -> Response {
    let result = tokio::spawn(async move {
        let runtime = runtime(&state)?;
        let id = container(&state.store, &name, false)?.id;
        let _guard = runtime.lock_lifecycle(&id).await;
        let record = container(&state.store, &id, false)?;
        start_container(&state, runtime, record).await
    })
    .await
    .unwrap_or_else(|_| Err(internal("container start interrupted")));
    match result {
        Ok(status) => status.into_response(),
        Err(error) => respond(error),
    }
}

async fn start_container(
    state: &EngineState,
    runtime: &Runtime,
    record: ContainerRecord,
) -> Result<StatusCode, Failure> {
    let auto_remove = config(&record)["HostConfig"]["AutoRemove"].as_bool() == Some(true);
    let last_exit = record.last_exit;
    let id = record.id;
    if !state
        .store
        .claim_start(&id)
        .map_err(|_| internal("unable to claim container start"))?
    {
        let record = container(&state.store, &id, false)?;
        return if record.status == "running" {
            Ok(StatusCode::NOT_MODIFIED)
        } else {
            Err(failure(
                StatusCode::CONFLICT,
                "container is not in a startable state",
            ))
        };
    }
    match runtime.start_monitor(&id) {
        Ok(mut child) => {
            let store = Arc::clone(&state.store);
            let runtime = runtime.clone();
            let id = id.clone();
            tokio::spawn(async move {
                if child.wait().await.is_ok_and(|status| status.success()) {
                    return;
                }
                if store
                    .container(&id, true)
                    .ok()
                    .flatten()
                    .is_some_and(|record| {
                        record.last_exit == last_exit && record.exit_code.is_none()
                    })
                {
                    let stopped = !runtime.ready(&id) || runtime.signal(&id, "KILL").await.is_ok();
                    fail_start(
                        &store,
                        &runtime,
                        &id,
                        auto_remove && stopped,
                        "container monitor exited without a status",
                    )
                    .await;
                }
            });
        }
        Err(error) => {
            let message = format!("unable to start container monitor: {error}");
            let removed = auto_remove && runtime.remove(&id).await.is_ok();
            let _ = state
                .store
                .finish_container(&id, 125, false, Some(&message), removed);
            return Err(internal(message));
        }
    }
    tokio::time::timeout(Duration::from_secs(25), async {
        loop {
            let record = container(&state.store, &id, true)?;
            if record.started {
                return Ok(StatusCode::NO_CONTENT);
            }
            if record.exit_code.is_some() {
                return Err(internal(
                    record
                        .runtime_error
                        .unwrap_or_else(|| "OCI runtime failed".to_owned()),
                ));
            }
            tokio::time::sleep(stream::POLL).await;
        }
    })
    .await
    .map_err(|_| {
        failure(
            StatusCode::GATEWAY_TIMEOUT,
            "timed out waiting for OCI runtime",
        )
    })?
}

async fn fail_start(store: &Store, runtime: &Runtime, id: &str, auto_remove: bool, message: &str) {
    let started = runtime.ready(id);
    let removed = auto_remove && runtime.remove(id).await.is_ok();
    let _ = store.finish_container(id, 125, started, Some(message), removed);
}

#[derive(Deserialize)]
struct WaitOptions {
    #[serde(default)]
    condition: String,
}

async fn wait(
    State(state): State<EngineState>,
    Path(name): Path<String>,
    Query(options): Query<WaitOptions>,
) -> Response {
    if !matches!(
        options.condition.as_str(),
        "" | "not-running" | "next-exit" | "removed"
    ) {
        return respond(invalid("unknown container wait condition"));
    }
    let record = match container(&state.store, &name, true) {
        Ok(record) => record,
        Err(error) => return respond(error),
    };
    let result = futures_stream::once(async move {
        let status = match (options.condition.as_str(), record.status.as_str()) {
            ("" | "not-running", "created") => Ok((0, None)),
            ("" | "not-running", _) if record.exit_code.is_some() => {
                Ok((record.exit_code.unwrap_or_default(), record.runtime_error))
            }
            (_, "removed") => Ok((record.exit_code.unwrap_or_default(), record.runtime_error)),
            ("removed", _) => wait_status(&state.store, &record.id, "removed", None).await,
            _ => {
                wait_status(
                    &state.store,
                    &record.id,
                    &options.condition,
                    Some(record.last_exit),
                )
                .await
            }
        };
        let body = match status {
            Ok((status, message)) => {
                json!({"StatusCode": status, "Error": message.map(|message| json!({"Message": message}))})
            }
            Err((_, message)) => json!({"StatusCode": 125, "Error": {"Message": message}}),
        };
        Ok::<_, Infallible>(Bytes::from(format!("{body}\n")))
    });
    // Docker waits for HTTP headers before starting the container. Flush JSON whitespace now.
    let body = futures_stream::iter([Ok(Bytes::from_static(b"\n"))]).chain(result);
    (
        [("content-type", "application/json")],
        Body::from_stream(body),
    )
        .into_response()
}

async fn wait_status(
    store: &Store,
    id: &str,
    condition: &str,
    after: Option<i64>,
) -> Result<(i64, Option<String>), Failure> {
    loop {
        let record = container(store, id, true)?;
        if let Some(sequence) = after
            && record.last_exit > sequence
            && let Some(exit) = store
                .exit_after(id, sequence)
                .map_err(|_| internal("unable to read container exit status"))?
        {
            return Ok(exit);
        }
        if record.status == "removed"
            || (after.is_none()
                && condition != "removed"
                && record.status == "exited"
                && record.exit_code.is_some())
            || (condition == "removed"
                && record.status == "exited"
                && record.runtime_error.is_some())
        {
            return Ok((record.exit_code.unwrap_or_default(), record.runtime_error));
        }
        tokio::time::sleep(stream::POLL).await;
    }
}

#[derive(Deserialize)]
struct ListOptions {
    #[serde(default)]
    all: String,
    #[serde(default)]
    filters: String,
}

async fn list(State(state): State<EngineState>, Query(options): Query<ListOptions>) -> Response {
    let filters = match ListFilters::parse(&options.filters) {
        Ok(filters) => filters,
        Err(message) => return respond(invalid(message)),
    };
    let all = stream::enabled(&options.all) || filters.includes_stopped();
    let records = match state.store.containers() {
        Ok(records) => records,
        Err(_) => return respond(internal("unable to list containers")),
    };
    let volume_root = state.runtime.as_ref().map(Runtime::volume_root);
    let records: Vec<_> = records.into_iter().filter(|record| all || matches!(record.status.as_str(), "running" | "restarting"))
        .filter_map(|record| {
            let config = config(&record);
            let status = status(&record);
            if !filters.matches(&config["Labels"], status) {
                return None;
            }
            let endpoint = state.store.network_endpoint(&record.id).ok().flatten();
            let running = status == "running";
            let health = state.runtime.as_ref().map(|runtime| health::read(&runtime.bundle(&record.id), &config)).unwrap_or_default();
            Some(json!({"Id": record.id, "Names": [format!("/{}", record.name)], "Image": config["Image"],
                "ImageID": record.image, "Command": command(&config), "Created": record.created, "Health": health["Status"], "ExitCode": record.exit_code,
                "Labels": config["Labels"], "State": status, "Status": status, "Ports": networks::public_ports(&config, running),
                "HostConfig": {"NetworkMode": config["HostConfig"]["NetworkMode"]},
                "NetworkSettings": networks::settings(endpoint, &config["HostConfig"]["PortBindings"], running),
                "Mounts": mounts::inspect(&config, volume_root.as_deref())}))
        }).collect();
    Json(records).into_response()
}

async fn inspect(State(state): State<EngineState>, Path(name): Path<String>) -> Response {
    let record = match container(&state.store, &name, false) {
        Ok(record) => record,
        Err(error) => return respond(error),
    };
    let config = config(&record);
    let name = format!("/{}", record.name);
    let volume_root = state.runtime.as_ref().map(Runtime::volume_root);
    let endpoint = match state.store.network_endpoint(&record.id) {
        Ok(endpoint) => endpoint,
        Err(_) => return respond(internal("unable to inspect network endpoint")),
    };
    let network = networks::settings(
        endpoint,
        &config["HostConfig"]["PortBindings"],
        record.status == "running",
    );
    let health = state
        .runtime
        .as_ref()
        .map(|runtime| health::read(&runtime.bundle(&record.id), &config))
        .unwrap_or_default();
    Json(json!({"Id": record.id, "Name": name, "Image": record.image, "Config": config,
        "HostConfig": config["HostConfig"], "NetworkSettings": network, "Mounts": mounts::inspect(&config, volume_root.as_deref()),
        "RestartCount": record.restart_count,
        "State": {"Status": status(&record), "Running": record.status == "running",
            "Restarting": record.status == "restarting",
            "ExitCode": record.exit_code.unwrap_or_default(), "Error": record.runtime_error.unwrap_or_default(), "Health": health}})).into_response()
}

fn config(record: &ContainerRecord) -> Value {
    serde_json::from_str(&record.config).unwrap_or(Value::Null)
}

fn command(config: &Value) -> String {
    config["Cmd"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(" ")
}

fn status(record: &ContainerRecord) -> &str {
    if record.status == "starting" {
        "created"
    } else {
        &record.status
    }
}

#[derive(Deserialize)]
struct KillOptions {
    #[serde(default)]
    signal: String,
}

async fn kill(
    State(state): State<EngineState>,
    Path(name): Path<String>,
    Query(options): Query<KillOptions>,
) -> Response {
    let signal = if options.signal.is_empty() {
        "KILL"
    } else {
        &options.signal
    };
    if signal.len() > 12 || !signal.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return respond(invalid("invalid signal"));
    }
    let runtime = match runtime(&state) {
        Ok(runtime) => runtime,
        Err(error) => return respond(error),
    };
    let record = match container(&state.store, &name, false) {
        Ok(record) => record,
        Err(error) => return respond(error),
    };
    if !matches!(record.status.as_str(), "running" | "restarting") {
        return respond(failure(StatusCode::CONFLICT, "container is not running"));
    }
    if state.store.mark_manually_stopped(&record.id).is_err() {
        return respond(internal("unable to update container stop state"));
    }
    if record.status == "restarting" {
        return StatusCode::NO_CONTENT.into_response();
    }
    match runtime.signal(&record.id, signal).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => respond(internal(error.to_string())),
    }
}

#[derive(Deserialize)]
struct StopOptions {
    t: Option<i32>,
    signal: Option<String>,
}

impl StopOptions {
    fn resolve<'a>(&'a self, config: &'a Value) -> (&'a str, i32) {
        let signal = self
            .signal
            .as_deref()
            .filter(|signal| !signal.is_empty())
            .or_else(|| {
                config["StopSignal"]
                    .as_str()
                    .filter(|signal| !signal.is_empty())
            })
            .unwrap_or("TERM");
        let timeout = self
            .t
            .or_else(|| {
                config["StopTimeout"]
                    .as_i64()
                    .and_then(|seconds| i32::try_from(seconds).ok())
            })
            .unwrap_or(10);
        (signal, timeout)
    }
}

async fn stop(
    State(state): State<EngineState>,
    Path(name): Path<String>,
    Query(options): Query<StopOptions>,
) -> Response {
    let result = async {
        let runtime = runtime(&state)?;
        let id = container(&state.store, &name, false)?.id;
        let _guard = runtime.lock_lifecycle(&id).await;
        let record = container(&state.store, &id, false)?;
        if !matches!(record.status.as_str(), "running" | "restarting") {
            return Ok(StatusCode::NOT_MODIFIED);
        }
        let config = config(&record);
        let (signal, timeout) = options.resolve(&config);
        stop_running(&state, runtime, &id, signal, timeout).await?;
        Ok(StatusCode::NO_CONTENT)
    }
    .await;
    match result {
        Ok(status) => status.into_response(),
        Err(error) => respond(error),
    }
}

async fn restart(
    State(state): State<EngineState>,
    Path(name): Path<String>,
    Query(options): Query<StopOptions>,
) -> Response {
    let result = tokio::spawn(async move {
        let runtime = runtime(&state)?;
        let id = container(&state.store, &name, false)?.id;
        let _guard = runtime.lock_lifecycle(&id).await;
        let mut record = container(&state.store, &id, false)?;
        let config = config(&record);
        if config["HostConfig"]["AutoRemove"].as_bool() == Some(true) {
            return Err(unsupported(
                "restart is not supported for auto-remove containers",
            ));
        }
        if matches!(record.status.as_str(), "running" | "restarting") {
            let (signal, timeout) = options.resolve(&config);
            stop_running(&state, runtime, &id, signal, timeout).await?;
            record = container(&state.store, &id, false)?;
        }
        start_container(&state, runtime, record).await
    })
    .await
    .unwrap_or_else(|_| Err(internal("container restart interrupted")));
    match result {
        Ok(status) => status.into_response(),
        Err(error) => respond(error),
    }
}

async fn stop_running(
    state: &EngineState,
    runtime: &Runtime,
    id: &str,
    signal: &str,
    seconds: i32,
) -> Result<(), Failure> {
    // Signal names must be passed as arguments without option prefixes.
    if signal.is_empty()
        || signal.len() > 12
        || !signal.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Err(invalid("invalid stop signal"));
    }
    state
        .store
        .mark_manually_stopped(id)
        .map_err(|_| internal("unable to update container stop state"))?;
    if container(&state.store, id, true)?.status == "restarting" {
        return tokio::time::timeout(
            Duration::from_secs(5),
            wait_status(&state.store, id, "not-running", None),
        )
        .await
        .map_err(|_| {
            failure(
                StatusCode::GATEWAY_TIMEOUT,
                "timed out waiting for container to stop",
            )
        })?
        .map(|_| ());
    }
    if let Err(error) = runtime.signal(id, signal).await {
        let record = container(&state.store, id, true)?;
        if record.status == "exited" || record.status == "removed" {
            return Ok(());
        }
        if record.status == "restarting" {
            return tokio::time::timeout(
                Duration::from_secs(5),
                wait_status(&state.store, id, "not-running", None),
            )
            .await
            .map_err(|_| {
                failure(
                    StatusCode::GATEWAY_TIMEOUT,
                    "timed out waiting for container to stop",
                )
            })?
            .map(|_| ());
        }
        return Err(internal(error.to_string()));
    }
    let status = wait_status(&state.store, id, "not-running", None);
    if seconds < 0 {
        return status.await.map(|_| ());
    }
    if let Ok(result) = tokio::time::timeout(Duration::from_secs(seconds as u64), status).await {
        return result.map(|_| ());
    }
    runtime
        .signal(id, "KILL")
        .await
        .map_err(|error| internal(error.to_string()))?;
    tokio::time::timeout(
        Duration::from_secs(5),
        wait_status(&state.store, id, "not-running", None),
    )
    .await
    .map_err(|_| {
        failure(
            StatusCode::GATEWAY_TIMEOUT,
            "timed out waiting for container to stop",
        )
    })?
    .map(|_| ())
}

#[derive(Deserialize)]
struct RemoveOptions {
    #[serde(default)]
    force: String,
}

async fn remove(
    State(state): State<EngineState>,
    Path(name): Path<String>,
    Query(options): Query<RemoveOptions>,
) -> Response {
    let result = async {
        let runtime = runtime(&state)?.clone();
        let id = container(&state.store, &name, false)?.id;
        let guard = runtime.lock_lifecycle(&id).await;
        let record = container(&state.store, &id, false)?;
        if matches!(record.status.as_str(), "running" | "restarting")
            && stream::enabled(&options.force)
        {
            stop_running(&state, &runtime, &record.id, "KILL", 5).await?;
            if container(&state.store, &record.id, true)?.status == "removed" {
                return Ok(());
            }
        }
        if !state
            .store
            .claim_remove(&record.id)
            .map_err(|_| internal("unable to mark container for removal"))?
        {
            return Err(failure(
                StatusCode::CONFLICT,
                "container must be stopped before removal",
            ));
        }
        let store = Arc::clone(&state.store);
        tokio::spawn(async move {
            let _guard = guard;
            runtime
                .remove(&record.id)
                .await
                .map_err(|error| internal(error.to_string()))?;
            store
                .complete_remove(&record.id)
                .map_err(|_| internal("unable to complete container removal"))
        })
        .await
        .map_err(|_| internal("container removal interrupted"))?
    }
    .await;
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => respond(error),
    }
}

#[cfg(test)]
mod tests {
    use super::RestartPolicy;
    use serde_json::json;

    #[test]
    fn restart_policy_parses_and_evaluates_rules() {
        let none = RestartPolicy::parse(&json!({})).unwrap();
        assert!(!none.enabled());
        assert!(!none.should_restart(1, 0));

        let unless_stopped = RestartPolicy::parse(&json!({"Name": "unless-stopped"})).unwrap();
        assert!(unless_stopped.enabled());
        assert!(unless_stopped.should_restart(0, 5));

        let on_failure =
            RestartPolicy::parse(&json!({"Name": "on-failure", "MaximumRetryCount": 2})).unwrap();
        assert!(on_failure.enabled());
        assert!(!on_failure.should_restart(0, 0));
        assert!(on_failure.should_restart(1, 0));
        assert!(on_failure.should_restart(1, 1));
        assert!(!on_failure.should_restart(1, 2));

        assert!(RestartPolicy::parse(&json!({"Name": "bogus"})).is_err());
        assert!(RestartPolicy::parse(&json!({"Name": "always", "MaximumRetryCount": 2})).is_err());
    }
}
