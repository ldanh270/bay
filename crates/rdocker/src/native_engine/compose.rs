use super::{
    build::Build,
    client::Client,
    commands::{change, options_and_operands},
};
use http_body_util::BodyExt;
use hyper::{Method, StatusCode};
use rdocker_compose::Project;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    time::Duration,
};

mod attach;
mod resources;
use resources::Resource;

const PROJECT: &str = "com.docker.compose.project";
const SERVICE: &str = "com.docker.compose.service";
const NATIVE: &str = "io.rdocker.compose.native";
const CONFIG_HASH: &str = "com.docker.compose.config-hash";

pub(super) enum Command {
    Up(Up),
    Build {
        services: Vec<String>,
        no_cache: bool,
    },
    Pull {
        services: Vec<String>,
        policy: PullPolicy,
    },
    Ps {
        all: bool,
        json: bool,
        quiet: bool,
        services: Vec<String>,
    },
    Logs {
        services: Vec<String>,
        follow: bool,
    },
    Exec {
        service: String,
        command: Vec<String>,
    },
    Change {
        action: String,
        services: Vec<String>,
        timeout: Option<String>,
    },
    Down {
        timeout: Option<String>,
        volumes: bool,
    },
}

pub(super) struct Up {
    wait: Option<Duration>,
    build: Option<bool>,
    recreate: Option<bool>,
    no_deps: bool,
    timeout: Option<String>,
    services: Vec<String>,
    pull: Option<PullPolicy>,
    attached: bool,
    abort_on_exit: bool,
    exit_code_from: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum PullPolicy {
    Missing,
    Always,
    Never,
}

impl PullPolicy {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "missing" | "if_not_present" => Ok(Self::Missing),
            "always" => Ok(Self::Always),
            "never" => Ok(Self::Never),
            _ => Err(format!("unsupported pull policy: {value}")),
        }
    }

    async fn ensure(self, engine: &Client, image: &str) -> Result<(), String> {
        match self {
            Self::Missing => ensure_image(engine, image).await,
            Self::Always => super::commands::pull_image(engine, image, None)
                .await
                .map(|_| ()),
            Self::Never => engine
                .get_json(&["images", image, "json"])
                .await
                .map(|_| ()),
        }
    }
}

pub(super) struct Operation {
    project: String,
    command: Command,
    definitions: Vec<Service>,
    networks: BTreeMap<String, Resource>,
    volumes: BTreeMap<String, Resource>,
    pulls: Vec<String>,
}

struct Service {
    name: String,
    image: String,
    container: String,
    config: Value,
    hash: String,
    build: Option<Build>,
    dependencies: BTreeMap<String, Dependency>,
    network: Option<String>,
    volumes: BTreeSet<String>,
    stop_timeout: Option<String>,
    pull: Option<PullPolicy>,
}

#[derive(Clone, Copy)]
enum Condition {
    Started,
    Healthy,
    Completed,
    Ready,
}

struct Dependency {
    condition: Condition,
    required: bool,
}

impl Command {
    pub(super) fn parse(args: &[&str]) -> Result<Self, String> {
        match args {
            ["up", options @ ..] => {
                let (flags, services) = options_and_operands(
                    options,
                    &[
                        "--wait-timeout",
                        "--timeout",
                        "-t",
                        "--pull",
                        "--exit-code-from",
                    ],
                    &[
                        "--detach",
                        "-d",
                        "--wait",
                        "--build",
                        "--no-build",
                        "--force-recreate",
                        "--no-recreate",
                        "--no-deps",
                        "--abort-on-container-exit",
                    ],
                )?;
                let should_wait = flags.has("--wait", "--wait");
                let attached = !should_wait && !flags.has("--detach", "-d");
                let exit_code_from = flags.value("--exit-code-from", "--exit-code-from");
                let abort_on_exit =
                    flags.has("--abort-on-container-exit", "--abort-on-container-exit");
                if !attached && (abort_on_exit || exit_code_from.is_some()) {
                    return Err("--abort-on-container-exit and --exit-code-from require attached Compose up".into());
                }
                let wait = if should_wait {
                    let seconds = flags
                        .value("--wait-timeout", "--wait-timeout")
                        .map_or(Ok(90), str::parse::<u64>)
                        .map_err(|_| "--wait-timeout requires seconds")?;
                    Some(Duration::from_secs(seconds))
                } else {
                    None
                };
                Ok(Self::Up(Up {
                    wait,
                    build: choice(&flags, "--build", "--no-build")?,
                    recreate: choice(&flags, "--force-recreate", "--no-recreate")?,
                    no_deps: flags.has("--no-deps", "--no-deps"),
                    timeout: flags.value("--timeout", "-t").map(str::to_owned),
                    services: strings(services),
                    pull: flags
                        .value("--pull", "--pull")
                        .map(PullPolicy::parse)
                        .transpose()?,
                    attached,
                    abort_on_exit: abort_on_exit || exit_code_from.is_some(),
                    exit_code_from: exit_code_from.map(str::to_owned),
                }))
            }
            ["ps", options @ ..] => {
                let (flags, services) = options_and_operands(
                    options,
                    &["--format", "--orphans"],
                    &["--all", "-a", "--quiet", "-q", "--no-trunc"],
                )?;
                let json = match flags.value("--format", "--format") {
                    Some("json") => true,
                    Some("table") | None => false,
                    _ => return Err("Compose ps supports table or json format".into()),
                };
                Ok(Self::Ps {
                    all: flags.has("--all", "-a"),
                    quiet: flags.has("--quiet", "-q"),
                    json,
                    services: strings(services),
                })
            }
            ["build", options @ ..] => {
                let (flags, services) = options_and_operands(options, &[], &["--no-cache"])?;
                Ok(Self::Build {
                    services: strings(services),
                    no_cache: flags.has("--no-cache", "--no-cache"),
                })
            }
            ["pull", options @ ..] => {
                let (flags, services) =
                    options_and_operands(options, &["--policy"], &["--quiet", "-q"])?;
                Ok(Self::Pull {
                    services: strings(services),
                    policy: flags
                        .value("--policy", "--policy")
                        .map_or(Ok(PullPolicy::Missing), PullPolicy::parse)?,
                })
            }
            ["logs", rest @ ..] => {
                let (flags, services) = options_and_operands(
                    rest,
                    &[],
                    &["--no-color", "--no-log-prefix", "--follow", "-f"],
                )?;
                Ok(Self::Logs {
                    services: strings(services),
                    follow: flags.has("--follow", "-f"),
                })
            }
            ["exec", rest @ ..] => {
                let rest = if matches!(rest.first().copied(), Some("-T" | "--no-tty")) {
                    &rest[1..]
                } else {
                    rest
                };
                let [service, command @ ..] = rest else {
                    return Err("Compose exec requires a service and command".into());
                };
                if command.is_empty() || service.starts_with('-') {
                    return Err("Compose exec requires a service and command".into());
                }
                Ok(Self::Exec {
                    service: (*service).into(),
                    command: strings(command.to_vec()),
                })
            }
            [action @ ("start" | "stop" | "restart"), rest @ ..] => {
                let (flags, services) = options_and_operands(rest, &["--timeout", "-t"], &[])?;
                Ok(Self::Change {
                    action: (*action).into(),
                    services: strings(services),
                    timeout: flags.value("--timeout", "-t").map(str::to_owned),
                })
            }
            ["down", rest @ ..] => {
                let (flags, services) =
                    options_and_operands(rest, &["--timeout", "-t"], &["--volumes", "-v"])?;
                if !services.is_empty() {
                    return Err("Compose down acts on the whole project".into());
                }
                Ok(Self::Down {
                    timeout: flags.value("--timeout", "-t").map(str::to_owned),
                    volumes: flags.has("--volumes", "-v"),
                })
            }
            [command, ..] => Err(format!(
                "unsupported native Compose command or options: {command}"
            )),
            [] => Err("missing native Compose subcommand".into()),
        }
    }

    pub(super) fn prepare(self, project: Project) -> Result<Operation, String> {
        let names = match &self {
            Self::Up(options) => options.services.as_slice(),
            Self::Build { services, .. }
            | Self::Pull { services, .. }
            | Self::Ps { services, .. }
            | Self::Logs { services, .. }
            | Self::Change { services, .. } => services,
            Self::Exec { service, .. } => std::slice::from_ref(service),
            Self::Down { .. } => &[],
        };
        for name in names {
            if !project.service_names().any(|service| service == name) {
                return Err(format!("no such service: {name}"));
            }
        }
        let networks = resources::read(&project, "networks")?;
        let volumes = resources::read(&project, "volumes")?;
        let pulls = if matches!(self, Self::Pull { .. }) {
            project
                .services()
                .filter(|(name, _)| {
                    names.is_empty() || names.iter().any(|selected| selected == name)
                })
                .filter_map(|(_, service)| {
                    service
                        .get("image")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        } else {
            Vec::new()
        };
        let definitions = match &self {
            Self::Up(options) => order_services(&project, names, options.no_deps)?
                .into_iter()
                .map(|name| {
                    let service = project
                        .services()
                        .find(|(key, _)| *key == name)
                        .expect("checked service")
                        .1;
                    Service::prepare(&project, name, service, &networks, &volumes)
                })
                .collect::<Result<_, _>>()?,
            Self::Build { .. } => project
                .services()
                .filter(|(name, _)| {
                    names.is_empty() || names.iter().any(|selected| selected == name)
                })
                .filter(|(_, config)| config.contains_key("build"))
                .map(|(name, config)| Service::for_build(&project.name, name, config))
                .collect::<Result<_, _>>()?,
            _ => Vec::new(),
        };
        if let Self::Up(options) = &self
            && let Some(name) = &options.exit_code_from
            && !definitions
                .iter()
                .any(|service: &Service| service.name == *name)
        {
            return Err(format!(
                "--exit-code-from service {name:?} is outside this run"
            ));
        }
        Ok(Operation {
            project: project.name,
            command: self,
            definitions,
            networks,
            volumes,
            pulls,
        })
    }
}

fn choice(flags: &super::commands::Flags<'_>, yes: &str, no: &str) -> Result<Option<bool>, String> {
    match (flags.has(yes, yes), flags.has(no, no)) {
        (true, true) => Err(format!("{yes} and {no} cannot be combined")),
        (true, false) => Ok(Some(true)),
        (false, true) => Ok(Some(false)),
        (false, false) => Ok(None),
    }
}

fn strings(values: Vec<&str>) -> Vec<String> {
    values.into_iter().map(str::to_owned).collect()
}

impl Service {
    fn for_build(project: &str, name: &str, service: &Map<String, Value>) -> Result<Self, String> {
        let image = match service.get("image").and_then(Value::as_str) {
            Some(image) if !image.is_empty() => image.into(),
            _ if service.contains_key("build") => format!("{project}-{name}:latest"),
            _ => return Err(format!("service {name}: image or build is required")),
        };
        let build = service
            .get("build")
            .map(|build| {
                let build = build.as_object().ok_or("build must be a mapping")?;
                Build::from_compose(
                    build,
                    &image,
                    service.get("platform").and_then(Value::as_str),
                )
            })
            .transpose()
            .map_err(|error| format!("service {name}: {error}"))?;
        Ok(Self {
            name: name.into(),
            image,
            container: format!("{project}-{name}-1"),
            config: Value::Null,
            hash: String::new(),
            build,
            dependencies: BTreeMap::new(),
            network: None,
            volumes: BTreeSet::new(),
            stop_timeout: None,
            pull: None,
        })
    }

    fn prepare(
        project: &Project,
        name: &str,
        service: &Map<String, Value>,
        networks: &BTreeMap<String, Resource>,
        volumes: &BTreeMap<String, Resource>,
    ) -> Result<Self, String> {
        let mut definition = Self::for_build(&project.name, name, service)?;
        let mut config = json!({"Image": definition.image, "HostConfig": {}});
        let mut mounts = Vec::new();
        definition.network = resources::network(service, name, networks, &mut config)
            .map_err(|error| format!("service {name}: {error}"))?;
        let mut labels = Map::new();
        for (field, value) in service {
            match field.as_str() {
                "command" => config["Cmd"] = value.clone(),
                "entrypoint" => config["Entrypoint"] = value.clone(),
                "working_dir" => config["WorkingDir"] = value.clone(),
                "user" => config["User"] = value.clone(),
                "environment" => {
                    let environment = value
                        .as_object()
                        .ok_or_else(|| format!("service {name}: invalid environment"))?;
                    config["Env"] = json!(
                        environment
                            .iter()
                            .map(|(key, value)| {
                                value
                                    .as_str()
                                    .map_or_else(|| key.clone(), |value| format!("{key}={value}"))
                            })
                            .collect::<Vec<_>>()
                    );
                }
                "labels" => {
                    labels = value
                        .as_object()
                        .ok_or_else(|| format!("service {name}: invalid labels"))?
                        .clone()
                }
                "volumes" => {
                    mounts.extend(
                        resources::mounts(value, volumes, &mut definition.volumes)
                            .map_err(|error| format!("service {name}: {error}"))?,
                    );
                }
                "configs" | "secrets" => {
                    mounts.extend(
                        resources::file_mounts(value, project, field)
                            .map_err(|error| format!("service {name}: {error}"))?,
                    );
                }
                "ports" => {
                    if definition.network.is_none() {
                        return Err(format!("service {name}: published ports require a network"));
                    }
                    config["HostConfig"]["PortBindings"] = resources::ports(value)
                        .map_err(|error| format!("service {name}: {error}"))?;
                }
                "stop_signal" => config["StopSignal"] = value.clone(),
                "stop_grace_period" => {
                    let delay = duration(
                        value
                            .as_str()
                            .ok_or("stop_grace_period must be a duration")?,
                    )?;
                    let seconds = delay.as_secs() + u64::from(delay.subsec_nanos() != 0);
                    definition.stop_timeout = Some(seconds.to_string());
                    config["StopTimeout"] = json!(seconds);
                }
                "read_only" => config["HostConfig"]["ReadonlyRootfs"] = value.clone(),
                "hostname" => config["Hostname"] = value.clone(),
                "container_name" => {
                    definition.container = value
                        .as_str()
                        .ok_or("container_name must be a string")?
                        .into()
                }
                "depends_on" => definition.dependencies = dependencies(service)?,
                "healthcheck" => config["Healthcheck"] = healthcheck(value)?,
                "pull_policy" => {
                    definition.pull = Some(PullPolicy::parse(
                        value.as_str().ok_or("pull_policy must be a string")?,
                    )?)
                }
                "restart" => {
                    let policy = value.as_str().ok_or("restart must be a string")?;
                    config["HostConfig"]["RestartPolicy"] =
                        super::commands::parse_restart_policy(policy)
                            .map_err(|error| format!("service {name}: {error}"))?;
                }
                "image" | "network_mode" | "networks" | "profiles" | "build" | "platform" => {}
                field if field.starts_with("x-") => {}
                _ => {
                    return Err(format!(
                        "service {name}: native Compose does not support {field}"
                    ));
                }
            }
        }
        if !mounts.is_empty() {
            config["HostConfig"]["Mounts"] = Value::Array(mounts);
        }
        labels.insert(PROJECT.into(), json!(project.name));
        labels.insert(SERVICE.into(), json!(name));
        labels.insert(NATIVE.into(), json!("1"));
        labels.remove(CONFIG_HASH);
        config["Labels"] = Value::Object(labels);
        let hash = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&config).map_err(|error| error.to_string())?)
        );
        config["Labels"][CONFIG_HASH] = json!(hash);
        definition.config = config;
        definition.hash = hash;
        Ok(definition)
    }
}

fn dependencies(service: &Map<String, Value>) -> Result<BTreeMap<String, Dependency>, String> {
    let Some(values) = service.get("depends_on") else {
        return Ok(BTreeMap::new());
    };
    values
        .as_object()
        .ok_or("depends_on must be a mapping")?
        .iter()
        .map(|(name, spec)| {
            let condition = match spec["condition"].as_str() {
                Some("service_started") | None => Condition::Started,
                Some("service_healthy") => Condition::Healthy,
                Some("service_completed_successfully") => Condition::Completed,
                Some(other) => return Err(format!("unsupported dependency condition {other}")),
            };
            if spec["restart"] == true {
                return Err("depends_on.restart is not yet supported".into());
            }
            Ok((
                name.clone(),
                Dependency {
                    condition,
                    required: spec["required"].as_bool().unwrap_or(true),
                },
            ))
        })
        .collect()
}

fn order_services<'a>(
    project: &'a Project,
    requested: &[String],
    no_deps: bool,
) -> Result<Vec<&'a str>, String> {
    let services: BTreeMap<_, _> = project.services().collect();
    let roots: Vec<_> = if requested.is_empty() {
        services.keys().copied().collect()
    } else {
        requested
            .iter()
            .filter_map(|name| services.get_key_value(name.as_str()).map(|(name, _)| *name))
            .collect()
    };
    if roots.is_empty() {
        return Err("no active Compose services".into());
    }
    let mut order = Vec::new();
    let mut visit = BTreeSet::new();
    let mut complete = BTreeSet::new();
    fn add<'a>(
        name: &'a str,
        services: &BTreeMap<&'a str, &'a Map<String, Value>>,
        active: &mut BTreeSet<&'a str>,
        complete: &mut BTreeSet<&'a str>,
        order: &mut Vec<&'a str>,
        no_deps: bool,
    ) -> Result<(), String> {
        if complete.contains(name) {
            return Ok(());
        }
        if active.len() >= 128 || !active.insert(name) {
            return Err(format!(
                "cyclic or excessively deep Compose dependency at {name}"
            ));
        }
        if !no_deps {
            for (dependency, spec) in dependencies(services[name])? {
                if let Some((dependency, _)) = services.get_key_value(dependency.as_str()) {
                    add(dependency, services, active, complete, order, false)?;
                } else if spec.required {
                    return Err(format!(
                        "service {name} requires unavailable service {dependency}"
                    ));
                }
            }
        }
        active.remove(name);
        complete.insert(name);
        order.push(name);
        Ok(())
    }
    for name in roots {
        add(
            name,
            &services,
            &mut visit,
            &mut complete,
            &mut order,
            no_deps,
        )?;
    }
    Ok(order)
}

fn duration(input: &str) -> Result<Duration, String> {
    let invalid = || format!("invalid duration {input:?}");
    if input == "0" {
        return Ok(Duration::ZERO);
    }
    if input.is_empty() {
        return Err(invalid());
    }
    let mut input = input;
    let mut seconds = 0.0;
    while !input.is_empty() {
        let number = input
            .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
            .ok_or_else(invalid)?;
        let (number, unit) = input.split_at(number);
        let number: f64 = number.parse().map_err(|_| invalid())?;
        let (prefix, multiplier) = [
            ("ns", 1e-9),
            ("us", 1e-6),
            ("µs", 1e-6),
            ("ms", 1e-3),
            ("s", 1.0),
            ("m", 60.0),
            ("h", 3600.0),
        ]
        .into_iter()
        .find(|(prefix, _)| unit.starts_with(prefix))
        .ok_or_else(invalid)?;
        seconds += number * multiplier;
        input = &unit[prefix.len()..];
    }
    Duration::try_from_secs_f64(seconds).map_err(|_| invalid())
}

fn healthcheck(value: &Value) -> Result<Value, String> {
    let fields = value.as_object().ok_or("healthcheck must be a mapping")?;
    if value["disable"] == true {
        return Ok(json!({"Test": ["NONE"]}));
    }
    let mut result = json!({});
    for (field, value) in fields {
        let key = match field.as_str() {
            "test" => {
                result["Test"] = match value {
                    Value::String(command) => json!(["CMD-SHELL", command]),
                    Value::Array(_) => value.clone(),
                    _ => return Err("healthcheck.test must be a string or list".into()),
                };
                continue;
            }
            "retries" => {
                result["Retries"] = value.clone();
                continue;
            }
            "interval" => "Interval",
            "timeout" => "Timeout",
            "start_period" => "StartPeriod",
            "start_interval" => "StartInterval",
            "disable" => continue,
            _ => return Err(format!("unsupported healthcheck option {field}")),
        };
        let nanos = duration(
            value
                .as_str()
                .ok_or("healthcheck durations require units")?,
        )?
        .as_nanos();
        result[key] = json!(u64::try_from(nanos).map_err(|_| "healthcheck duration is too large")?);
    }
    Ok(result)
}

impl Operation {
    pub(super) async fn execute(&self, engine: &Client) -> Result<u8, String> {
        let lock = match self.command {
            Command::Up(_)
            | Command::Build { .. }
            | Command::Down { .. }
            | Command::Change { .. } => engine.lock_project(&self.project).await?,
            _ => None,
        };
        if let Command::Build { no_cache, .. } = &self.command {
            for service in &self.definitions {
                let mut build = service.build.clone().expect("selected build service");
                build.no_cache |= no_cache;
                println!("{}", build.execute(engine).await?);
            }
            return Ok(0);
        }
        if let Command::Pull { policy, .. } = self.command {
            for image in &self.pulls {
                policy.ensure(engine, image).await?;
            }
            return Ok(0);
        }
        let mut inventory = owned_inventory(engine, &self.project).await?;
        if matches!(self.command, Command::Up(_))
            && recover_replacements(engine, &inventory).await?
        {
            inventory = owned_inventory(engine, &self.project).await?;
        }
        let owned: Vec<_> = inventory.iter().collect();
        match &self.command {
            Command::Up(options) => return self.up(engine, &owned, options, lock).await,
            Command::Ps {
                all,
                json,
                quiet,
                services,
            } => {
                print_inventory(&selected(&owned, services), *all, *json, *quiet);
            }
            Command::Down { timeout, volumes } => {
                let query = timeout_query(timeout.as_deref());
                for row in owned {
                    let id = container_id(row)?;
                    if row["State"] == "running" {
                        change(engine, id, "stop", &query).await?;
                    }
                    remove(engine, id, false).await?;
                }
                for network in self.networks.values() {
                    network.remove(engine, "networks").await?;
                }
                if *volumes {
                    for volume in self.volumes.values() {
                        volume.remove(engine, "volumes").await?;
                    }
                }
            }
            Command::Change {
                action,
                services,
                timeout,
            } => {
                for row in require_selected(&owned, services)? {
                    change(
                        engine,
                        container_id(row)?,
                        action,
                        &timeout_query(timeout.as_deref()),
                    )
                    .await?;
                }
            }
            Command::Logs { services, follow } => {
                let rows = require_selected(&owned, services)?;
                if *follow {
                    let mut tasks = tokio::task::JoinSet::new();
                    for row in rows {
                        let engine = engine.clone();
                        let id = container_id(row)?.to_owned();
                        tasks.spawn(async move { write_logs(&engine, &id, true).await });
                    }
                    while let Some(result) = tasks.join_next().await {
                        result.map_err(|error| error.to_string())??;
                    }
                } else {
                    for row in rows {
                        write_logs(engine, container_id(row)?, false).await?;
                    }
                }
            }
            Command::Exec { service, command } => {
                let rows = require_selected(&owned, std::slice::from_ref(service))?;
                let row = rows
                    .into_iter()
                    .find(|row| row["State"] == "running")
                    .ok_or_else(|| format!("service {service} is not running"))?;
                let mut arguments = vec!["--", container_id(row)?];
                arguments.extend(command.iter().map(String::as_str));
                return super::commands::exec(engine, &arguments).await;
            }
            Command::Build { .. } | Command::Pull { .. } => {
                unreachable!("handled before inventory")
            }
        }
        Ok(0)
    }

    async fn up(
        &self,
        engine: &Client,
        owned: &[&Value],
        options: &Up,
        lock: Option<std::fs::File>,
    ) -> Result<u8, String> {
        let mut current = BTreeMap::new();
        for row in owned {
            let name = content(&row["Labels"][SERVICE]);
            if current.insert(name, *row).is_some() {
                return Err(format!("service {name} has multiple containers"));
            }
        }
        let mut images = BTreeMap::new();
        let mut networks = BTreeSet::new();
        let mut volumes = BTreeSet::new();
        let mut job_services = BTreeSet::new();
        for service in &self.definitions {
            images.insert(
                service.name.as_str(),
                prepare_image(engine, service, options.build, options.pull).await?,
            );
            networks.extend(service.network.as_deref());
            volumes.extend(service.volumes.iter().map(String::as_str));
            if !options.no_deps {
                job_services.extend(service.dependencies.iter().filter_map(|(name, spec)| {
                    matches!(spec.condition, Condition::Completed).then_some(name.as_str())
                }));
            }
        }
        for network in networks {
            self.networks[network].ensure(engine, "networks").await?;
        }
        for volume in volumes {
            self.volumes[volume].ensure(engine, "volumes").await?;
        }

        let deadline =
            tokio::time::Instant::now() + options.wait.unwrap_or(Duration::from_secs(90));
        let mut started: BTreeMap<&str, String> = BTreeMap::new();
        for service in &self.definitions {
            if !options.no_deps {
                for (name, dependency) in &service.dependencies {
                    if let Some(id) = started.get(name.as_str()) {
                        let result =
                            wait_for(engine, id, name, dependency.condition, deadline).await;
                        if dependency.required {
                            result?;
                        } else if let Err(error) = result {
                            eprintln!("rdocker: {error}");
                        }
                    }
                }
            }
            let tolerate_completed = job_services.contains(service.name.as_str());
            let rendered = &images[service.name.as_str()];
            let current = current.get(service.name.as_str());
            let id = if let Some(row) = current {
                let changed = row["Labels"][CONFIG_HASH] != service.hash
                    || row["ImageID"] != *rendered
                    || container_name(row)? != service.container;
                if options.recreate == Some(true) || (options.recreate.is_none() && changed) {
                    replace(engine, service, row, options.timeout.as_deref()).await?
                } else {
                    let id = container_id(row)?;
                    if row["State"] != "running"
                        && !(tolerate_completed && succeeded(engine, id).await?)
                    {
                        change(engine, id, "start", &[]).await?;
                    }
                    id.into()
                }
            } else {
                create_and_start(engine, service).await?
            };
            started.insert(service.name.as_str(), id);
            if !options.attached {
                println!("{}", service.container);
            }
        }
        if options.wait.is_some() {
            for (name, id) in &started {
                let condition = if job_services.contains(name) {
                    Condition::Completed
                } else {
                    Condition::Ready
                };
                wait_for(engine, id, name, condition, deadline).await?;
            }
        }
        if options.attached {
            drop(lock);
            attach::run(engine, started, options).await
        } else {
            Ok(0)
        }
    }
}

async fn prepare_image(
    engine: &Client,
    service: &Service,
    build: Option<bool>,
    pull: Option<PullPolicy>,
) -> Result<String, String> {
    let key = ["images", service.image.as_str(), "json"];
    match (&service.build, build) {
        (Some(spec), Some(true)) => {
            spec.execute(engine).await?;
        }
        (Some(spec), None) => {
            if !image_exists(engine, &key).await? {
                spec.execute(engine).await?;
            }
        }
        (Some(_), Some(false)) if !image_exists(engine, &key).await? => {
            return Err(format!(
                "image {} is missing and building was disabled",
                service.image
            ));
        }
        (None, _) => {
            pull.or(service.pull)
                .unwrap_or(PullPolicy::Missing)
                .ensure(engine, &service.image)
                .await?
        }
        _ => {}
    }
    let image = engine.get_json(&key).await?;
    image["Id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "image response is missing an ID".into())
}

async fn image_exists(engine: &Client, path: &[&str]) -> Result<bool, String> {
    match engine.request(Method::GET, path, &[], None).await {
        Ok(_) => Ok(true),
        Err(error) if error.status == Some(StatusCode::NOT_FOUND) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn timeout_query(timeout: Option<&str>) -> Vec<(&str, &str)> {
    timeout.into_iter().map(|value| ("t", value)).collect()
}

async fn create_and_start(engine: &Client, service: &Service) -> Result<String, String> {
    let created = engine
        .json(
            Method::POST,
            &["containers", "create"],
            &[("name", &service.container)],
            Some(&service.config),
        )
        .await?;
    let id = container_id(&created)?;
    if let Err(error) = change(engine, id, "start", &[]).await {
        let cleanup = remove(engine, id, true).await;
        return Err(combine_errors(error, cleanup));
    }
    Ok(id.into())
}

async fn replace(
    engine: &Client,
    service: &Service,
    previous: &Value,
    timeout: Option<&str>,
) -> Result<String, String> {
    let old_id = container_id(previous)?;
    let old_name = container_name(previous)?;
    let running = previous["State"] == "running";
    if running {
        change(
            engine,
            old_id,
            "stop",
            &timeout_query(timeout.or(service.stop_timeout.as_deref())),
        )
        .await?;
    }
    let previous_state = if running { "running" } else { "stopped" };
    let backup = format!("rdocker-replacing-{old_id}.{previous_state}.{old_name}");
    if let Err(error) = rename(engine, old_id, &backup).await {
        let recovery = if running {
            change(engine, old_id, "start", &[]).await
        } else {
            Ok(())
        };
        return Err(combine_errors(error, recovery));
    }
    let id = match create_and_start(engine, service).await {
        Ok(id) => id,
        Err(error) => {
            let recovery = async {
                rename(engine, old_id, old_name).await?;
                if running {
                    change(engine, old_id, "start", &[]).await?;
                }
                Ok(())
            }
            .await;
            return Err(combine_errors(error, recovery));
        }
    };
    remove(engine, old_id, false).await?;
    Ok(id)
}

async fn rename(engine: &Client, id: &str, name: &str) -> Result<(), String> {
    engine
        .request(
            Method::POST,
            &["containers", id, "rename"],
            &[("name", name)],
            None,
        )
        .await?;
    Ok(())
}

async fn owned_inventory(engine: &Client, project: &str) -> Result<Vec<Value>, String> {
    let filters =
        json!({"label": [format!("{PROJECT}={project}"), format!("{NATIVE}=1")]}).to_string();
    let inventory = engine
        .json(
            Method::GET,
            &["containers", "json"],
            &[("all", "1"), ("filters", &filters)],
            None,
        )
        .await?;
    let Value::Array(containers) = inventory else {
        return Err("engine did not return a container list".into());
    };
    Ok(containers
        .into_iter()
        .filter(|row| row["Labels"][PROJECT] == project && row["Labels"][NATIVE] == "1")
        .collect())
}

fn replacement_backup(row: &Value) -> Option<(&str, bool)> {
    let name = container_name(row)
        .ok()?
        .strip_prefix("rdocker-replacing-")?;
    let (id, metadata) = name.split_once('.')?;
    if id != container_id(row).ok()? {
        return None;
    }
    let (state, original) = metadata.split_once('.')?;
    match state {
        "running" => Some((original, true)),
        "stopped" => Some((original, false)),
        _ => None,
    }
}

async fn recover_replacements(engine: &Client, inventory: &[Value]) -> Result<bool, String> {
    let mut recovered = false;
    for backup in inventory {
        let Some((original, was_running)) = replacement_backup(backup) else {
            continue;
        };
        let service = &backup["Labels"][SERVICE];
        let id = container_id(backup)?;
        let mut related = inventory
            .iter()
            .filter(|row| row["Labels"][SERVICE] == *service && container_id(row).ok() != Some(id));
        match (related.next(), related.next()) {
            (_, Some(_)) => {
                return Err(format!(
                    "ambiguous replacement recovery for service {service}"
                ));
            }
            (Some(row), None) if replacement_backup(row).is_some() => {
                return Err(format!(
                    "multiple replacement backups for service {service}"
                ));
            }
            (Some(row), None) if matches!(content(&row["State"]), "running" | "exited") => {
                remove(engine, id, false).await?;
            }
            (replacement, None) => {
                if let Some(row) = replacement {
                    remove(engine, container_id(row)?, true).await?;
                }
                rename(engine, id, original).await?;
                if was_running {
                    change(engine, id, "start", &[]).await?;
                }
            }
        }
        recovered = true;
    }
    Ok(recovered)
}

async fn remove(engine: &Client, id: &str, force: bool) -> Result<(), String> {
    let force = if force { "1" } else { "0" };
    engine
        .request(
            Method::DELETE,
            &["containers", id],
            &[("force", force)],
            None,
        )
        .await?;
    Ok(())
}

fn combine_errors(error: String, recovery: Result<(), String>) -> String {
    match recovery {
        Ok(()) => error,
        Err(recovery) => format!("{error}; recovery failed: {recovery}"),
    }
}

async fn succeeded(engine: &Client, id: &str) -> Result<bool, String> {
    let state = engine.get_json(&["containers", id, "json"]).await?;
    Ok(state["State"]["Status"] == "exited" && state["State"]["ExitCode"] == 0)
}

async fn wait_for(
    engine: &Client,
    id: &str,
    service: &str,
    condition: Condition,
    deadline: tokio::time::Instant,
) -> Result<(), String> {
    let wait = async {
        loop {
            let value = engine.get_json(&["containers", id, "json"]).await?;
            let state = &value["State"];
            let status = content(&state["Status"]);
            match condition {
                Condition::Started if state["Running"] == true => return Ok(()),
                Condition::Ready if state["Running"] == true && state["Health"].is_null() => {
                    return Ok(());
                }
                Condition::Completed if status == "exited" && state["ExitCode"] == 0 => {
                    return Ok(());
                }
                Condition::Healthy | Condition::Ready
                    if state["Health"]["Status"] == "healthy" && state["Running"] == true =>
                {
                    return Ok(());
                }
                Condition::Healthy | Condition::Ready
                    if state["Health"]["Status"] == "unhealthy" =>
                {
                    return Err(format!("service {service} is unhealthy"));
                }
                _ if matches!(status, "exited" | "dead") => {
                    return Err(format!(
                        "service {service} {status} with code {}",
                        state["ExitCode"]
                    ));
                }
                _ => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    };
    tokio::time::timeout_at(deadline, wait)
        .await
        .map_err(|_| format!("timed out waiting for service {service}"))?
}

pub(super) async fn ensure_image(engine: &Client, image: &str) -> Result<(), String> {
    match engine
        .request(Method::GET, &["images", image, "json"], &[], None)
        .await
    {
        Ok(_) => Ok(()),
        Err(error) if error.status == Some(StatusCode::NOT_FOUND) => {
            engine
                .request(
                    Method::POST,
                    &["images", "create"],
                    &[("fromImage", image)],
                    None,
                )
                .await?;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn selected<'a>(rows: &[&'a Value], services: &[String]) -> Vec<&'a Value> {
    rows.iter()
        .copied()
        .filter(|row| {
            services.is_empty() || services.iter().any(|name| row["Labels"][SERVICE] == *name)
        })
        .collect()
}

fn require_selected<'a>(rows: &[&'a Value], services: &[String]) -> Result<Vec<&'a Value>, String> {
    let rows = selected(rows, services);
    for name in services {
        if !rows.iter().any(|row| row["Labels"][SERVICE] == *name) {
            return Err(format!("no container for service {name}"));
        }
    }
    Ok(rows)
}

fn container_id(row: &Value) -> Result<&str, String> {
    row["Id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or("engine response is missing a container ID".into())
}

fn container_name(row: &Value) -> Result<&str, String> {
    row["Names"][0]
        .as_str()
        .map(|name| name.trim_start_matches('/'))
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "engine response is missing a container name".into())
}

fn content(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn print_inventory(rows: &[&Value], all: bool, json: bool, quiet: bool) {
    let rows = rows
        .iter()
        .filter(|row| all || row["State"] == "running")
        .map(|row| {
            json!({"ID": row["Id"], "Name": content(&row["Names"][0]).trim_start_matches('/'),
            "Image": row["Image"], "Service": row["Labels"][SERVICE], "State": row["State"],
            "Status": row["Status"], "Health": content(&row["Health"]), "ExitCode": row["ExitCode"]})
        });
    if quiet {
        for row in rows {
            println!("{}", content(&row["ID"]));
        }
    } else if json {
        println!("{}", Value::Array(rows.collect()));
    } else {
        println!("NAME\tIMAGE\tSERVICE\tSTATE");
        for row in rows {
            println!(
                "{}\t{}\t{}\t{}",
                content(&row["Name"]),
                content(&row["Image"]),
                content(&row["Service"]),
                content(&row["State"])
            );
        }
    }
}

async fn write_logs(engine: &Client, id: &str, follow: bool) -> Result<(), String> {
    let body = engine
        .request(
            Method::GET,
            &["containers", id, "logs"],
            &[
                ("stdout", "1"),
                ("stderr", "1"),
                ("follow", if follow { "1" } else { "0" }),
            ],
            None,
        )
        .await?
        .into_body();
    write_stream(body).await
}

pub(super) async fn write_stream(mut body: hyper::body::Incoming) -> Result<(), String> {
    let mut pending = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|error| format!("could not read engine logs: {error}"))?;
        if let Ok(bytes) = frame.into_data() {
            pending.extend_from_slice(&bytes);
            let consumed = write_log_frames(&pending)?;
            pending.drain(..consumed);
        }
    }
    if !pending.is_empty() {
        return Err("truncated log frame".into());
    }
    Ok(())
}

fn write_log_frames(bytes: &[u8]) -> Result<usize, String> {
    let mut remaining = bytes;
    while let Some((header, payload)) = remaining.split_at_checked(8) {
        let length = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if length > 16 * 1024 {
            return Err("invalid log frame length".into());
        }
        let Some((frame, following)) = payload.split_at_checked(length) else {
            break;
        };
        match header[0] {
            1 => io::stdout().lock().write_all(frame),
            2 => io::stderr().lock().write_all(frame),
            _ => return Err("unexpected log stream".into()),
        }
        .map_err(|error| error.to_string())?;
        remaining = following;
    }
    Ok(bytes.len() - remaining.len())
}
