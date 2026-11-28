use crate::{
    BuildGraph, BuildRequest,
    filesystem::{self, Ignore, Tree},
    frontend::{
        Command, Instruction, Network, RunMount, Source, command_form, expand, flags, words,
    },
    image::{BuiltImage, CachedImage, Image},
    invalid,
    mounts::RunMounts,
    network,
};
use rdocker_images::{
    BlobStore,
    registry::{self, RegistryAuth},
    rootfs::apply_layer,
};
use rdocker_runtime::{
    Process,
    bundle::{
        SecurityOptions, UserNamespace, current_uid_gid_bounds, resolve_user,
        write_rootless_configured,
    },
    network::resolver_ipv4,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    os::{fd::AsRawFd, unix::ffi::OsStrExt},
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::io::AsyncReadExt;
use tokio::process::Command as ChildCommand;

type Arguments = BTreeMap<String, String>;

const DEFAULT_SHELL: &[&str] = &["/bin/sh", "-c"];
const DEFAULT_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

#[derive(Clone, Deserialize, Serialize)]
struct StageResult {
    image: Image,
    args: Arguments,
}

pub async fn solve(
    request: &BuildRequest,
    graph: &BuildGraph,
    blobs: &BlobStore,
    data: &Path,
    youki: &Path,
    lookup: impl Fn(&str) -> io::Result<Option<CachedImage>>,
    canceled: &AtomicBool,
) -> io::Result<BuiltImage> {
    let egress = std::env::var_os("RDOCKER_SLIRP4NETNS")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    fs::create_dir_all(data)?;
    let cache = data.join("cache");
    fs::create_dir_all(&cache)?;
    let locks = data.join("stage-locks");
    fs::create_dir_all(&locks)?;
    let bases = data.join("pinned-bases");
    fs::create_dir_all(&bases)?;
    let build = tempfile::Builder::new().prefix("build-").tempdir_in(data)?;
    let context_root = fs::canonicalize(&request.context)?;
    let context_directory = build.path().join("context");
    fs::create_dir(&context_directory)?;
    let inputs_needed = graph.required.iter().any(|&index| {
        graph.stages[index]
            .instructions
            .iter()
            .any(|step| {
                matches!(step.instruction, Instruction::Copy { source: None, .. }) ||
                matches!(&step.instruction, Instruction::Run(_, _, mounts) if mounts.iter().any(|mount| matches!(mount, RunMount::Bind { .. })))
            })
    });
    let context = if inputs_needed {
        if build.path().canonicalize()?.starts_with(&context_root) {
            return Err(invalid(
                "build context contains the daemon builder directory",
            ));
        }
        let ignore = Ignore::load(&context_root, &request.dockerfile)?;
        filesystem::stage_context(&context_root, &context_directory, &ignore)?;
        filesystem::snapshot(&context_directory)?
    } else {
        Tree::new()
    };
    let mut images = BTreeMap::new();
    let mut stages: BTreeMap<usize, (String, StageResult)> = BTreeMap::new();
    for &index in &graph.required {
        check_cancel(canceled)?;
        let stage = &graph.stages[index];
        let base = match &stage.base {
            Source::Empty => (String::from("scratch"), Image::empty(), Arguments::new()),
            Source::Image(name) => {
                let base = load_image(
                    name,
                    request.pull,
                    blobs,
                    &lookup,
                    &mut images,
                    &bases,
                    canceled,
                )
                .await?;
                (base.id.clone(), Image::load(base)?, Arguments::new())
            }
            Source::Stage(previous) => {
                let (key, base) = &stages[previous];
                (key.clone(), base.image.clone(), base.args.clone())
            }
        };
        let (base_id, mut image, mut args) = base;
        let mut dependencies = Vec::new();
        let mut context_sources = BTreeSet::new();
        for step in &stage.instructions {
            if matches!(&step.instruction, Instruction::Run(_, _, mounts) if mounts.iter().any(|mount| matches!(mount, RunMount::Bind { .. })))
            {
                context_sources.insert(context_directory.clone());
            }
            if let Instruction::Copy {
                source, paths, add, ..
            } = &step.instruction
            {
                match source {
                    Some(Source::Stage(previous)) => dependencies.push(stages[previous].0.clone()),
                    Some(Source::Image(name)) => {
                        let source = load_image(
                            name,
                            request.pull,
                            blobs,
                            &lookup,
                            &mut images,
                            &bases,
                            canceled,
                        )
                        .await?;
                        dependencies.push(source.id.clone());
                    }
                    Some(Source::Empty) => unreachable!("COPY cannot select scratch"),
                    None => {
                        for source in &paths[..paths.len() - 1] {
                            if source.contains(['$', '\\']) {
                                context_sources.insert(context_directory.clone());
                                continue;
                            }
                            if *add && source.contains("://") {
                                return Err(invalid(format!(
                                    "Dockerfile line {}: remote ADD sources are unsupported",
                                    step.line
                                )));
                            }
                            let matches = filesystem::matching_sources(&context_directory, source)
                                .map_err(|error| {
                                    io::Error::new(
                                        error.kind(),
                                        format!("Dockerfile line {}: {error}", step.line),
                                    )
                                })?;
                            context_sources.extend(matches);
                        }
                    }
                }
            }
        }
        let mut key = Sha256::new();
        key.update(b"rdocker-build-stage-v2\0");
        let uses_egress = egress.is_some() && stage.instructions.iter().any(|step| {
            matches!(&step.instruction, Instruction::Run(_, mode, _) if permits_egress(graph.network, *mode))
        });
        serde_json::to_writer(
            &mut key,
            &(
                &base_id,
                &dependencies,
                &stage
                    .instructions
                    .iter()
                    .map(|step| &step.instruction)
                    .collect::<Vec<_>>(),
                &request.args,
                &graph.global_args,
                graph.network,
                uses_egress,
            ),
        )
        .map_err(io::Error::other)?;
        if !context_sources.is_empty() {
            for (path, entry) in context.iter().filter(|(path, _)| {
                let path = context_directory.join(path);
                context_sources
                    .iter()
                    .any(|source| path.starts_with(source))
            }) {
                let path = path.as_os_str().as_bytes();
                key.update((path.len() as u64).to_le_bytes());
                key.update(path);
                let mut entry = entry.clone();
                // BuildKit checks content and metadata for COPY; touching a source alone preserves cache.
                entry.mtime = 0;
                serde_json::to_writer(&mut key, &entry).map_err(io::Error::other)?;
            }
        }
        let key = format!("{:x}", key.finalize());
        let _stage_lock = lock_file(&locks.join(&key), canceled).await?;
        let cache_file = cache.join(&key);
        if !request.no_cache
            && let Ok(file) = fs::File::open(&cache_file)
            && let Ok(result) = serde_json::from_reader::<_, StageResult>(file)
            && result.image.has_blobs(blobs)
        {
            stages.insert(index, (key, result));
            continue;
        }
        let stage_directory = build.path().join(format!("stage-{index}"));
        let root = stage_directory.join("rootfs");
        fs::create_dir_all(&root)?;
        image.extract(blobs, &root)?;
        let before = filesystem::snapshot(&root)?;
        let mut changed_command = false;
        for step in &stage.instructions {
            check_cancel(canceled)?;
            let result: io::Result<()> = async {
                let config = image.settings();
                if let Instruction::Arg(name, default) = &step.instruction {
                    if let Some(value) = request
                        .args
                        .get(name)
                        .cloned()
                        .or_else(|| {
                            default
                                .as_ref()
                                .map(|value| expand(value, &variables(config, &args)))
                        })
                        .or_else(|| args.get(name).cloned())
                        .or_else(|| graph.global_args.get(name).cloned())
                    {
                        args.insert(name.clone(), value);
                    }
                    return Ok(());
                }
                let values = variables(config, &args);
                let expanded = |text: &str| expand(text, &values);
                match &step.instruction {
                    Instruction::Arg(..) => unreachable!("ARG handled before expansion"),
                    Instruction::Env(assignments) => {
                        let mut environment = string_list(&config["Env"]);
                        for (key, value) in assignments {
                            if let Some(index) = environment.iter().position(|item| {
                                item.split_once('=').is_some_and(|(name, _)| name == key)
                            }) {
                                environment[index] = format!("{key}={}", expanded(value));
                            } else {
                                environment.push(format!("{key}={}", expanded(value)));
                            }
                        }
                        config["Env"] = json!(environment);
                    }
                    Instruction::Label(assignments) => {
                        for (key, value) in assignments {
                            config["Labels"][key] = json!(expanded(value));
                        }
                    }
                    Instruction::Run(command, network, mounts) => {
                        let mut environment = values.clone();
                        environment
                            .entry("PATH".to_owned())
                            .or_insert_with(|| DEFAULT_PATH.to_owned());
                        let process = Process {
                            args: command_args(command, config),
                            env: environment
                                .into_iter()
                                .map(|(name, value)| format!("{name}={value}"))
                                .collect(),
                            cwd: workdir(config).to_owned(),
                            user: config["User"].as_str().unwrap_or_default().to_owned(),
                        };
                        let mut mounts = RunMounts::prepare(
                            &root,
                            &context_directory,
                            data,
                            mounts,
                            expanded,
                            canceled,
                        )
                        .await?;
                        let helper = egress
                            .as_deref()
                            .filter(|_| permits_egress(graph.network, *network));
                        run(
                            &stage_directory,
                            data,
                            youki,
                            &process,
                            helper,
                            &mut mounts,
                            canceled,
                        )
                        .await?;
                        mounts.cleanup()?;
                    }
                    Instruction::Copy {
                        source,
                        paths,
                        chmod,
                        chown,
                        add,
                    } => {
                        let source_root;
                        let copy_root = if let Some(source) = source {
                            let source_image = match source {
                                Source::Stage(previous) => stages[previous].1.image.clone(),
                                Source::Image(name) => Image::load(&images[name])?,
                                Source::Empty => unreachable!("COPY cannot select scratch"),
                            };
                            source_root = tempfile::Builder::new()
                                .prefix("copy-")
                                .tempdir_in(build.path())?;
                            source_image.extract(blobs, source_root.path())?;
                            source_root.path()
                        } else {
                            context_directory.as_path()
                        };
                        let chmod = chmod
                            .as_deref()
                            .map(|mode| {
                                u32::from_str_radix(&expanded(mode), 8)
                                    .ok()
                                    .filter(|mode| *mode <= 0o7777)
                                    .ok_or_else(|| {
                                        invalid("COPY --chmod only supports octal modes")
                                    })
                            })
                            .transpose()?;
                        let chown = chown
                            .as_deref()
                            .map(|spec| {
                                let expanded = expanded(spec);
                                let (max_uid, max_gid) = current_uid_gid_bounds().unwrap_or((0, 0));
                                resolve_user(&root, &expanded, max_uid, max_gid)
                            })
                            .transpose()?;
                        let (destination, sources) = paths.split_last().expect("COPY has operands");
                        let destination = expanded(destination);
                        let mut selected = Vec::new();
                        for source in sources {
                            let source = expanded(source);
                            if *add && source.contains("://") {
                                return Err(invalid("remote ADD sources are unsupported"));
                            }
                            selected.extend(filesystem::matching_sources(copy_root, &source)?);
                        }
                        let target = Path::new(workdir(config)).join(&destination);
                        let target_directory = destination.ends_with('/')
                            || filesystem::resolve(&root, &target, true)?.is_dir();
                        if selected.len() > 1 && !target_directory {
                            return Err(invalid(
                                "COPY with multiple sources requires a directory destination",
                            ));
                        }
                        for source in selected {
                            let kind = source.symlink_metadata()?;
                            let copied = if *add
                                && kind.is_file()
                                && let Some(media_type) = filesystem::archive_type(&source)?
                            {
                                let destination = filesystem::resolve(&root, &target, true)?;
                                fs::create_dir_all(&destination)?;
                                apply_layer(&destination, &source, media_type)?;
                                destination
                            } else if kind.is_dir() {
                                filesystem::copy(&source, &root, &target, chmod, true)?;
                                filesystem::resolve(&root, &target, true)?
                            } else {
                                let destination = if target_directory {
                                    target.join(
                                        source
                                            .file_name()
                                            .ok_or_else(|| invalid("COPY source has no name"))?,
                                    )
                                } else {
                                    target.clone()
                                };
                                filesystem::copy(&source, &root, &destination, chmod, false)?;
                                filesystem::resolve(&root, &destination, false)?
                            };
                            if let Some((uid, gid)) = chown
                                && current_uid_gid_bounds().is_some()
                            {
                                chown_tree(&copied, uid, gid)?;
                            }
                        }
                    }
                    Instruction::Command(command) => {
                        config["Cmd"] = json!(command_args(command, config));
                        changed_command = true;
                    }
                    Instruction::Entrypoint(command) => {
                        config["Entrypoint"] = json!(command_args(command, config));
                        if !changed_command {
                            config["Cmd"] = Value::Null;
                        }
                    }
                    Instruction::Shell(shell) => config["Shell"] = json!(shell),
                    Instruction::Workdir(path) => {
                        let path = words(path)?.join(" ");
                        let path = Path::new(workdir(config)).join(expanded(&path));
                        let path = Path::new("/").join(filesystem::normalize(&path)?);
                        fs::create_dir_all(filesystem::resolve(&root, &path, true)?)?;
                        config["WorkingDir"] = json!(path);
                    }
                    Instruction::User(user) => config["User"] = json!(expanded(user)),
                    Instruction::Expose(ports) => {
                        for port in ports {
                            let port = exposed_port(&expanded(port))?;
                            config["ExposedPorts"][port] = json!({});
                        }
                    }
                    Instruction::Volume(paths) => {
                        for path in paths {
                            let path = expanded(path);
                            if !path.starts_with('/') {
                                return Err(invalid("VOLUME path must be absolute"));
                            }
                            config["Volumes"][path] = json!({});
                        }
                    }
                    Instruction::StopSignal(signal) => {
                        config["StopSignal"] = json!(expanded(signal))
                    }
                    Instruction::Maintainer(author) => {
                        config["Labels"]["maintainer"] = json!(author)
                    }
                    Instruction::HealthCheck(command) => {
                        config["Healthcheck"] = healthcheck(command)?
                    }
                }
                Ok(())
            }
            .await;
            if let Err(error) = result {
                return Err(io::Error::new(
                    error.kind(),
                    format!("Dockerfile line {}: {error}", step.line),
                ));
            }
        }
        let after = filesystem::snapshot(&root)?;
        image.layer(blobs, &root, &before, &after)?;
        let result = StageResult { image, args };
        check_cancel(canceled)?;
        let file = tempfile::NamedTempFile::new_in(&cache)?;
        serde_json::to_writer(file.as_file(), &result).map_err(io::Error::other)?;
        file.persist(&cache_file)?;
        stages.insert(index, (key, result));
    }
    check_cancel(canceled)?;
    stages
        .remove(&graph.requested)
        .expect("requested stage")
        .1
        .image
        .publish(blobs)
}

async fn load_image<'a>(
    name: &str,
    pull: bool,
    blobs: &BlobStore,
    lookup: &impl Fn(&str) -> io::Result<Option<CachedImage>>,
    images: &'a mut BTreeMap<String, CachedImage>,
    cache: &Path,
    canceled: &AtomicBool,
) -> io::Result<&'a CachedImage> {
    if !images.contains_key(name) {
        let pinned = name
            .contains('@')
            .then(|| cache.join(format!("{:x}", Sha256::digest(name.as_bytes()))));
        let cached = if pull {
            None
        } else {
            lookup(name)?.or_else(|| {
                let file = fs::File::open(pinned.as_ref()?).ok()?;
                let cached: CachedImage = serde_json::from_reader(file).ok()?;
                Image::load(&cached)
                    .ok()?
                    .has_blobs(blobs)
                    .then_some(cached)
            })
        };
        let image = match cached {
            Some(image) => image,
            None => {
                let image = tokio::select! {
                    result = registry::pull(blobs, name, &RegistryAuth::Anonymous) => result.map_err(|error| {
                        io::Error::other(format!("unable to resolve build image {name}: {error}"))
                    })?,
                    failure = wait_cancel(canceled) => return Err(failure),
                };
                let image = CachedImage {
                    id: image.id,
                    config_json: image.config_json,
                    manifest_json: image.manifest_json,
                };
                if let Some(pinned) = pinned {
                    let file = tempfile::NamedTempFile::new_in(cache)?;
                    serde_json::to_writer(file.as_file(), &image).map_err(io::Error::other)?;
                    file.persist(pinned)?;
                }
                image
            }
        };
        images.insert(name.to_owned(), image);
    }
    Ok(&images[name])
}

fn variables(config: &Value, args: &Arguments) -> Arguments {
    let mut values = args.clone();
    for value in config["Env"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if let Some((name, value)) = value.split_once('=') {
            values.insert(name.to_owned(), value.to_owned());
        }
    }
    values
}

fn string_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn workdir(config: &Value) -> &str {
    config["WorkingDir"]
        .as_str()
        .filter(|directory| !directory.is_empty())
        .unwrap_or("/")
}

fn command_args(command: &Command, config: &Value) -> Vec<String> {
    match command {
        Command::Exec(args) => args.clone(),
        Command::Shell(script) => {
            let mut shell = string_list(&config["Shell"]);
            if shell.is_empty() {
                shell.extend(DEFAULT_SHELL.iter().map(|part| (*part).to_owned()));
            }
            shell.push(script.clone());
            shell
        }
    }
}

fn exposed_port(value: &str) -> io::Result<String> {
    let (port, protocol) = value.split_once('/').unwrap_or((value, "tcp"));
    if port.parse::<u16>().is_ok_and(|port| port > 0) && matches!(protocol, "tcp" | "udp" | "sctp")
    {
        Ok(format!("{port}/{protocol}"))
    } else {
        Err(invalid(format!("invalid exposed port {value:?}")))
    }
}

fn healthcheck(input: &str) -> io::Result<Value> {
    if input.eq_ignore_ascii_case("none") {
        return Ok(json!({"Test": ["NONE"]}));
    }
    let (options, command) = flags(input)?;
    let (instruction, command) = command
        .split_once(char::is_whitespace)
        .ok_or_else(|| invalid("HEALTHCHECK requires CMD or NONE"))?;
    if !instruction.eq_ignore_ascii_case("cmd") {
        return Err(invalid("HEALTHCHECK requires CMD or NONE"));
    }
    let test = match command_form(command.trim_start())? {
        Command::Exec(mut args) => {
            args.insert(0, "CMD".to_owned());
            args
        }
        Command::Shell(command) => vec!["CMD-SHELL".to_owned(), command],
    };
    let mut health = json!({"Test": test});
    for (option, value) in options {
        let name = match option {
            "interval" => "Interval",
            "timeout" => "Timeout",
            "start-period" => "StartPeriod",
            "start-interval" => "StartInterval",
            "retries" => {
                health["Retries"] = json!(
                    value
                        .parse::<u32>()
                        .ok()
                        .filter(|count| *count > 0)
                        .ok_or_else(|| invalid("invalid HEALTHCHECK retry count"))?
                );
                continue;
            }
            _ => return Err(invalid(format!("unknown HEALTHCHECK option {option:?}"))),
        };
        health[name] = json!(duration(value)?);
    }
    Ok(health)
}

fn duration(input: &str) -> io::Result<u64> {
    let mut rest = input;
    let mut nanos = 0_u64;
    while !rest.is_empty() {
        let split = rest
            .find(|ch: char| !(ch.is_ascii_digit() || ch == '.'))
            .ok_or_else(|| invalid("duration is missing a unit"))?;
        let value = rest[..split]
            .parse::<f64>()
            .map_err(|_| invalid("invalid duration value"))?;
        let units = &rest[split..];
        let (unit, multiplier) = [
            ("ms", 1e6),
            ("us", 1e3),
            ("µs", 1e3),
            ("ns", 1.0),
            ("s", 1e9),
            ("m", 60e9),
            ("h", 3600e9),
        ]
        .into_iter()
        .find(|(unit, _)| units.starts_with(unit))
        .ok_or_else(|| invalid("invalid duration unit"))?;
        let part = value * multiplier;
        if !part.is_finite() || part > i64::MAX as f64 {
            return Err(invalid("duration exceeds maximum value"));
        }
        nanos = nanos
            .checked_add(part as u64)
            .ok_or_else(|| invalid("duration exceeds maximum value"))?;
        rest = &units[unit.len()..];
    }
    if nanos == 0 || nanos > i64::MAX as u64 {
        return Err(invalid(
            "duration must be positive and within nanosecond range",
        ));
    }
    Ok(nanos)
}

fn check_cancel(canceled: &AtomicBool) -> io::Result<()> {
    if canceled.load(Ordering::Relaxed) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "build canceled"))
    } else {
        Ok(())
    }
}

fn permits_egress(build: Network, instruction: Option<Network>) -> bool {
    matches!(build, Network::Default) && !matches!(instruction, Some(Network::None))
}

pub(crate) async fn lock_file(path: &Path, canceled: &AtomicBool) -> io::Result<fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    loop {
        check_cancel(canceled)?;
        // The descriptor remains open for the lifetime of the stage computation.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(file);
        }
        let failure = io::Error::last_os_error();
        match failure.kind() {
            io::ErrorKind::Interrupted => {}
            io::ErrorKind::WouldBlock => tokio::time::sleep(Duration::from_millis(50)).await,
            _ => return Err(failure),
        }
    }
}

async fn wait_cancel(canceled: &AtomicBool) -> io::Error {
    loop {
        if let Err(error) = check_cancel(canceled) {
            return error;
        }
        tokio::time::sleep(Duration::from_millis(125)).await;
    }
}

async fn run(
    bundle: &Path,
    data: &Path,
    youki: &Path,
    process: &Process,
    helper: Option<&Path>,
    mounts: &mut RunMounts<'_>,
    canceled: &AtomicBool,
) -> io::Result<()> {
    if process.args.first().is_none_or(String::is_empty) {
        return Err(invalid("RUN requires an executable"));
    }
    let state = tempfile::Builder::new().prefix("oci-").tempdir_in(data)?;
    let resolver;
    let (uid, gid) = if helper.is_some() {
        let contents = resolver_ipv4()?
            .into_iter()
            .take(3)
            .map(|server| format!("nameserver {server}\n"))
            .collect::<String>();
        resolver = state.path().join("resolv.conf");
        fs::write(&resolver, contents)?;
        mounts.bind_resolver(&resolver)?;
        (0, 0)
    } else {
        unsafe { (libc::geteuid(), libc::getegid()) }
    };
    let userns = if let Some((max_uid, max_gid)) = current_uid_gid_bounds() {
        UserNamespace::Inherited { max_uid, max_gid }
    } else {
        UserNamespace::Single { uid, gid }
    };
    write_rootless_configured(
        bundle,
        process,
        userns,
        false,
        &mounts.binds,
        None,
        &SecurityOptions::default(),
    )?;
    let config_path = bundle.join("config.json");
    if !mounts.tmpfs.is_empty() || helper.is_some() {
        let mut config: Value =
            serde_json::from_reader(fs::File::open(&config_path)?).map_err(io::Error::other)?;
        config["mounts"]
            .as_array_mut()
            .expect("runtime mounts list")
            .extend(mounts.tmpfs.iter().cloned());
        if helper.is_some() {
            config["linux"]["namespaces"]
                .as_array_mut()
                .expect("runtime namespaces list")
                .retain(|namespace| namespace["type"] != "network");
        }
        serde_json::to_writer(fs::File::create(&config_path)?, &config)
            .map_err(io::Error::other)?;
    }
    let operation = async {
        let (mut child, _network) = tokio::select! {
            result = network::launch(youki, state.path(), bundle, helper) => result?,
            error = wait_cancel(canceled) => return Err(error),
        };
        let mut stderr = child.stderr.take().expect("piped stderr");
        let mut diagnostics = Vec::new();
        let transfer = async {
            let mut buffer = [0; 4096];
            loop {
                let count = stderr.read(&mut buffer).await?;
                if count == 0 {
                    break;
                }
                diagnostics.extend_from_slice(
                    &buffer[..count.min(8192usize.saturating_sub(diagnostics.len()))],
                );
            }
            child.wait().await
        };
        let cancellation = async {
            loop {
                check_cancel(canceled)?;
                tokio::time::sleep(Duration::from_millis(125)).await;
            }
        };
        let status = tokio::select! {
            result = transfer => result?,
            result = cancellation => {
                let _ = child.kill().await;
                return result;
            }
        };
        if status.success() {
            Ok(())
        } else {
            Err(invalid(format!(
                "RUN {status}: {}",
                String::from_utf8_lossy(&diagnostics).trim()
            )))
        }
    }
    .await;
    if state.path().join("build").exists() {
        let mut cleanup = ChildCommand::new(youki);
        cleanup
            .arg("--root")
            .arg(state.path())
            .args(["delete", "--force", "build"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let _ = tokio::time::timeout(Duration::from_secs(5), cleanup.status()).await;
    }
    fs::remove_file(config_path)?;
    operation
}

fn chown_tree(path: &Path, uid: u32, gid: u32) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    std::os::unix::fs::lchown(path, Some(uid), Some(gid))?;
    if metadata.is_dir() {
        for entry in fs::read_dir(path)? {
            chown_tree(&entry?.path(), uid, gid)?;
        }
    }
    Ok(())
}
