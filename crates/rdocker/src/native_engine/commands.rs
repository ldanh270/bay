use std::io::{self, Write};

use http_body_util::BodyExt;
use hyper::{Method, StatusCode};
use serde_json::{Value, json};

use super::{build::Build, client::Client, compose};

pub(super) async fn run(engine: &Client, args: &[&str]) -> Result<u8, String> {
    match args {
        [command @ ("info" | "version"), options @ ..] => {
            let (flags, operands) = options_and_operands(options, &["--format", "-f"], &[])?;
            no_operands(&operands)?;
            let value = engine.get_json(&[command]).await?;
            let value = if *command == "version" {
                json!({"Server": value, "Client": {"Version": env!("CARGO_PKG_VERSION")}})
            } else {
                value
            };
            formatted(&value, flags.value("--format", "-f"))?;
        }
        ["container", "ls" | "list" | "ps", options @ ..] | ["ps", options @ ..] => {
            container_list(engine, options).await?
        }
        ["image", "ls" | "list", options @ ..] | ["images", options @ ..] => {
            image_list(engine, options).await?
        }
        [group @ ("container" | "image"), "inspect", options @ ..] => {
            inspect(engine, Some(group), options).await?
        }
        ["inspect", options @ ..] => inspect(engine, None, options).await?,
        [
            "container",
            "start" | "stop" | "restart" | "kill" | "rm" | "wait",
            ..,
        ] => lifecycle(engine, &args[1..]).await?,
        ["start" | "stop" | "restart" | "kill" | "rm" | "wait", ..] => {
            lifecycle(engine, args).await?
        }
        ["container", "logs", options @ ..] | ["logs", options @ ..] => {
            logs(engine, options).await?
        }
        ["container", "run", options @ ..] | ["run", options @ ..] => {
            return run_container(engine, options, false).await;
        }
        ["container", "create", options @ ..] | ["create", options @ ..] => {
            return run_container(engine, options, true).await;
        }
        ["container", "exec", options @ ..] | ["exec", options @ ..] => {
            return exec(engine, options).await;
        }
        ["image", "pull", options @ ..] | ["pull", options @ ..] => pull(engine, options).await?,
        ["image", "rm", options @ ..] | ["rmi", options @ ..] => {
            remove_images(engine, options).await?
        }
        ["image", "tag", options @ ..] | ["tag", options @ ..] => tag(engine, options).await?,
        ["image", "save", options @ ..] | ["save", options @ ..] => save(engine, options).await?,
        [kind @ ("network" | "volume"), action, options @ ..] => {
            resource(engine, kind, action, options).await?;
        }
        ["build", input @ ..] => println!("{}", Build::from_cli(input)?.execute(engine).await?),
        [command, ..] => return Err(format!("unsupported native command: {command}")),
        [] => return Err("missing command".into()),
    }
    Ok(0)
}

async fn resource(
    engine: &Client,
    kind: &str,
    action: &str,
    options: &[&str],
) -> Result<(), String> {
    let path = if kind == "network" {
        "networks"
    } else {
        "volumes"
    };
    match action {
        "ls" | "list" => {
            let (flags, operands) = options_and_operands(
                options,
                &["--format", "--filter", "-f"],
                &["--quiet", "-q", "--no-trunc"],
            )?;
            no_operands(&operands)?;
            let filters = flags
                .0
                .iter()
                .filter_map(|(name, value)| {
                    matches!(*name, "--filter" | "-f")
                        .then_some(*value)
                        .flatten()
                })
                .map(|value| {
                    value
                        .strip_prefix("label=")
                        .filter(|label| !label.is_empty())
                        .ok_or_else(|| format!("unsupported {kind} filter: {value}"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let response = engine.get_json(&[path]).await?;
            let rows = if kind == "volume" {
                &response["Volumes"]
            } else {
                &response
            };
            let quiet = flags.has("--quiet", "-q");
            let format = flags.value("--format", "--format");
            if !quiet && format.is_none() {
                println!("NAME\tDRIVER");
            }
            for row in array(rows)? {
                if !filters.iter().all(|label| match label.split_once('=') {
                    Some((key, expected)) => row["Labels"][key] == expected,
                    None => row["Labels"].get(*label).is_some(),
                }) {
                    continue;
                }
                if quiet {
                    let value = if kind == "volume" {
                        text(&row["Name"])
                    } else {
                        text(&row["Id"])
                    };
                    println!("{value}");
                } else {
                    formatted(row, format.or(Some("{{.Name}}\t{{.Driver}}")))?;
                }
            }
        }
        "inspect" => {
            let (flags, names) = options_and_operands(options, &["--format", "-f"], &[])?;
            if names.is_empty() {
                return Err(format!("{kind} inspect requires a name or ID"));
            }
            let format = flags.value("--format", "-f");
            let mut rows = Vec::new();
            for name in names {
                let row = engine.get_json(&[path, name]).await?;
                if format.is_some() {
                    formatted(&row, format)?;
                } else {
                    rows.push(row);
                }
            }
            if format.is_none() {
                formatted(&Value::Array(rows), None)?;
            }
        }
        "create" => {
            let (flags, names) =
                options_and_operands(options, &["--driver", "-d", "--label"], &[])?;
            let [name] = names.as_slice() else {
                return Err(format!("{kind} create requires one name"));
            };
            let driver = flags
                .value("--driver", "-d")
                .unwrap_or(if kind == "network" { "bridge" } else { "local" });
            let labels = flags
                .0
                .iter()
                .filter_map(|(name, value)| (*name == "--label").then_some(*value).flatten())
                .map(|label| label.split_once('=').unwrap_or((label, "")))
                .collect::<std::collections::BTreeMap<_, _>>();
            let body = json!({"Name": name, "Driver": driver, "Labels": labels});
            let row = engine
                .json(Method::POST, &[path, "create"], &[], Some(&body))
                .await?;
            println!(
                "{}",
                if kind == "volume" {
                    text(&row["Name"])
                } else {
                    text(&row["Id"])
                }
            );
        }
        "rm" => {
            let (_, names) = options_and_operands(options, &[], &[])?;
            if names.is_empty() {
                return Err(format!("{kind} rm requires a name or ID"));
            }
            for name in names {
                engine
                    .request(Method::DELETE, &[path, name], &[], None)
                    .await?;
                println!("{name}");
            }
        }
        _ => return Err(format!("unsupported {kind} command: {action}")),
    }
    Ok(())
}

async fn container_list(engine: &Client, options: &[&str]) -> Result<(), String> {
    let (flags, operands) = options_and_operands(
        options,
        &["--format", "-f"],
        &["--all", "-a", "--quiet", "-q", "--no-trunc"],
    )?;
    no_operands(&operands)?;
    let all = if flags.has("--all", "-a") { "1" } else { "0" };
    let result = engine
        .json(Method::GET, &["containers", "json"], &[("all", all)], None)
        .await?;
    if !flags.has("--quiet", "-q") && flags.value("--format", "-f").is_none() {
        println!("CONTAINER ID\tIMAGE\tSTATUS\tNAMES");
    }
    for row in array(&result)? {
        let id = text(&row["Id"]);
        let id = if flags.has("--no-trunc", "--no-trunc") {
            id
        } else {
            id.get(..12).unwrap_or(id)
        };
        let names = array(&row["Names"])?
            .iter()
            .map(|value| text(value).trim_start_matches('/'))
            .collect::<Vec<_>>()
            .join(",");
        let ports = row["Ports"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|port| {
                let protocol = port["Type"].as_str().unwrap_or("tcp");
                if let Some(host) = port["PublicPort"].as_u64() {
                    format!(
                        "{}:{host}->{}{}{}",
                        text(&port["IP"]),
                        port["PrivatePort"],
                        '/',
                        protocol
                    )
                } else {
                    format!("{}/{protocol}", port["PrivatePort"])
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let data = json!({"ID": id, "Names": names, "Image": row["Image"], "State": row["State"],
            "Status": row["Status"], "Command": row["Command"], "Ports": ports});
        if flags.has("--quiet", "-q") {
            println!("{id}");
        } else {
            formatted(
                &data,
                Some(
                    flags
                        .value("--format", "-f")
                        .unwrap_or("{{.ID}}\t{{.Image}}\t{{.Status}}\t{{.Names}}"),
                ),
            )?;
        }
    }
    Ok(())
}

async fn image_list(engine: &Client, options: &[&str]) -> Result<(), String> {
    let (flags, operands) = options_and_operands(
        options,
        &["--format", "-f"],
        &["--all", "-a", "--digests", "--no-trunc", "--quiet", "-q"],
    )?;
    no_operands(&operands)?;
    let result = engine.get_json(&["images", "json"]).await?;
    let quiet = flags.has("--quiet", "-q");
    let digests = flags.has("--digests", "--digests");
    if !quiet && flags.value("--format", "-f").is_none() {
        if digests {
            println!("REPOSITORY\tTAG\tDIGEST\tIMAGE ID\tSIZE");
        } else {
            println!("REPOSITORY\tTAG\tIMAGE ID\tSIZE");
        }
    }
    for row in array(&result)? {
        let id = text(&row["Id"]);
        let id = if flags.has("--no-trunc", "--no-trunc") {
            id
        } else {
            id.strip_prefix("sha256:")
                .unwrap_or(id)
                .get(..12)
                .unwrap_or(id)
        };
        if quiet {
            println!("{id}");
            continue;
        }
        let tags = row["RepoTags"].as_array().into_iter().flatten();
        let digested = row["RepoDigests"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str()?.split_once('@'))
            .collect::<Vec<_>>();
        let references = tags
            .filter_map(|tag| tag.as_str()?.rsplit_once(':'))
            .chain(digested.iter().filter_map(|(name, _)| {
                let has_tag = row["RepoTags"].as_array().into_iter().flatten().any(|tag| {
                    text(tag)
                        .rsplit_once(':')
                        .is_some_and(|(repo, _)| repo == *name)
                });
                (!has_tag).then_some((*name, "<none>"))
            }))
            .collect::<Vec<_>>();
        let references = if references.is_empty() {
            vec![("<none>", "<none>")]
        } else {
            references
        };
        for (repository, tag) in references {
            let digest = digested
                .iter()
                .find(|(name, _)| *name == repository)
                .map_or("<none>", |(_, digest)| *digest);
            let data = json!({"ID": id, "Repository": repository, "Tag": tag, "Digest": digest,
                "Size": format!("{} B", row["Size"].as_u64().unwrap_or_default())});
            let default = if digests {
                "{{.Repository}}\t{{.Tag}}\t{{.Digest}}\t{{.ID}}\t{{.Size}}"
            } else {
                "{{.Repository}}\t{{.Tag}}\t{{.ID}}\t{{.Size}}"
            };
            formatted(
                &data,
                Some(flags.value("--format", "-f").unwrap_or(default)),
            )?;
        }
    }
    Ok(())
}

async fn inspect(engine: &Client, group: Option<&str>, options: &[&str]) -> Result<(), String> {
    let (flags, ids) = options_and_operands(options, &["--format", "-f"], &[])?;
    let mut rows = Vec::new();
    if ids.is_empty() {
        return Err("inspect requires a container or image".into());
    }
    for id in ids {
        let value = if group == Some("image") {
            engine.get_json(&["images", id, "json"]).await?
        } else {
            match engine
                .request(Method::GET, &["containers", id, "json"], &[], None)
                .await
            {
                Ok(response) => super::client::decode(response).await?,
                Err(error) if error.status == Some(StatusCode::NOT_FOUND) && group.is_none() => {
                    engine.get_json(&["images", id, "json"]).await?
                }
                Err(error) => return Err(error.into()),
            }
        };
        if let Some(format) = flags.value("--format", "-f") {
            formatted(&value, Some(format))?;
        } else {
            rows.push(value);
        }
    }
    if flags.value("--format", "-f").is_none() {
        formatted(&Value::Array(rows), None)?;
    }
    Ok(())
}

async fn lifecycle(engine: &Client, args: &[&str]) -> Result<(), String> {
    let command = args[0];
    let (values, switches) = match command {
        "rm" => (&[][..], &["--force", "-f"][..]),
        "stop" | "restart" => (
            &["--time", "--timeout", "-t", "--signal", "-s"][..],
            &[][..],
        ),
        "kill" => (&["--signal", "-s"][..], &[][..]),
        _ => (&[][..], &[][..]),
    };
    let (flags, ids) = options_and_operands(&args[1..], values, switches)?;
    if ids.is_empty() {
        return Err(format!("{command} requires a container"));
    }
    let mut query = Vec::new();
    if let Some(value) = flags
        .value("--time", "-t")
        .or_else(|| flags.value("--timeout", "--timeout"))
    {
        query.push(("t", value));
    }
    if let Some(signal) = flags.value("--signal", "-s") {
        query.push(("signal", signal));
    }
    for id in ids {
        if command == "wait" {
            println!("{}", wait_for_exit(engine, id).await?);
        } else if command == "rm" {
            let force = if flags.has("--force", "-f") { "1" } else { "0" };
            engine
                .request(
                    Method::DELETE,
                    &["containers", id],
                    &[("force", force)],
                    None,
                )
                .await?;
            println!("{id}");
        } else {
            change(engine, id, command, &query).await?;
            println!("{id}");
        }
    }
    Ok(())
}

pub(super) async fn change(
    engine: &Client,
    id: &str,
    action: &str,
    query: &[(&str, &str)],
) -> Result<(), String> {
    match engine
        .request(Method::POST, &["containers", id, action], query, None)
        .await
    {
        Ok(_) => Ok(()),
        Err(error)
            if matches!(action, "start" | "stop")
                && error.status == Some(StatusCode::NOT_MODIFIED) =>
        {
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

async fn logs(engine: &Client, arguments: &[&str]) -> Result<(), String> {
    let (flags, ids) = options_and_operands(
        arguments,
        &["--tail", "-n", "--since", "--until"],
        &["--follow", "-f", "--timestamps", "-t"],
    )?;
    let [id] = ids.as_slice() else {
        return Err("logs requires one container".into());
    };
    let mut query = vec![("stdout", "1"), ("stderr", "1")];
    if flags.has("--follow", "-f") {
        query.push(("follow", "1"));
    }
    if flags.has("--timestamps", "-t") {
        query.push(("timestamps", "1"));
    }
    for (name, value) in [
        ("tail", flags.value("--tail", "-n")),
        ("since", flags.value("--since", "--since")),
        ("until", flags.value("--until", "--until")),
    ] {
        if let Some(value) = value {
            query.push((name, value));
        }
    }
    let response = engine
        .request(Method::GET, &["containers", id, "logs"], &query, None)
        .await?;
    compose::write_stream(response.into_body()).await
}

async fn run_container(
    engine: &Client,
    arguments: &[&str],
    create_only: bool,
) -> Result<u8, String> {
    let (flags, arguments) = process_options(
        arguments,
        &[
            "--name",
            "--pull",
            "--network",
            "--entrypoint",
            "--env",
            "-e",
            "--workdir",
            "-w",
            "--user",
            "-u",
            "--cap-drop",
            "--mount",
            "--volume",
            "-v",
            "--stop-timeout",
            "--stop-signal",
            "--restart",
        ],
        &["--detach", "-d", "--rm", "--read-only"],
    )?;
    let Some((image, command)) = arguments.split_first() else {
        return Err("run requires an image".into());
    };
    match flags.value("--pull", "--pull").unwrap_or("missing") {
        "never" => {}
        "missing" => compose::ensure_image(engine, image).await?,
        "always" => {
            pull_image(engine, image, None).await?;
        }
        policy => return Err(format!("unsupported pull policy: {policy}")),
    }
    let detached = flags.has("--detach", "-d");
    let remove = flags.has("--rm", "--rm");
    let mut config = process_config(&flags, command);
    config["Image"] = json!(image);
    config["HostConfig"] = json!({"NetworkMode": flags.value("--network", "--network").unwrap_or("none"),
        "AutoRemove": (detached || create_only) && remove, "ReadonlyRootfs": flags.has("--read-only", "--read-only")});
    if let Some(timeout) = flags.value("--stop-timeout", "--stop-timeout") {
        config["StopTimeout"] = json!(
            timeout
                .parse::<i32>()
                .map_err(|_| "--stop-timeout expects seconds")?
        );
    }
    if let Some(signal) = flags.value("--stop-signal", "--stop-signal") {
        config["StopSignal"] = json!(signal);
    }
    if let Some(restart) = flags.value("--restart", "--restart") {
        config["HostConfig"]["RestartPolicy"] = parse_restart_policy(restart)?;
    }
    let mounts = flags
        .0
        .iter()
        .filter_map(|(name, value)| match (*name, value) {
            ("--mount", Some(value)) => Some(parse_mount(value)),
            ("--volume" | "-v", Some(value)) => Some(parse_short_mount(value)),
            _ => None,
        })
        .collect::<Result<Vec<_>, _>>()?;
    for mount in &mounts {
        if mount["Type"] != "volume" {
            continue;
        }
        let name = text(&mount["Source"]);
        let request = json!({"Name": name, "Driver": "local"});
        engine
            .request(Method::POST, &["volumes", "create"], &[], Some(&request))
            .await?;
    }
    if !mounts.is_empty() {
        config["HostConfig"]["Mounts"] = Value::Array(mounts);
    }
    let capabilities: Vec<_> = flags
        .0
        .iter()
        .filter_map(|(name, value)| (*name == "--cap-drop").then_some(*value).flatten())
        .collect();
    if !capabilities.is_empty() {
        config["HostConfig"]["CapDrop"] = json!(capabilities);
    }
    if let Some(entrypoint) = flags.value("--entrypoint", "--entrypoint") {
        config["Entrypoint"] = if entrypoint.is_empty() {
            json!([])
        } else {
            json!([entrypoint])
        };
    }
    let query = flags.value("--name", "--name").map(|name| [("name", name)]);
    let created = engine
        .json(
            Method::POST,
            &["containers", "create"],
            query.as_ref().map_or(&[][..], |query| &query[..]),
            Some(&config),
        )
        .await?;
    let id = text(&created["Id"]);
    if id.is_empty() {
        return Err("engine response is missing a container ID".into());
    }
    if create_only {
        println!("{id}");
        return Ok(0);
    }
    if let Err(error) = change(engine, id, "start", &[]).await {
        if remove {
            let _ = engine
                .request(Method::DELETE, &["containers", id], &[("force", "1")], None)
                .await;
        }
        eprintln!("rdocker: {error}");
        return Ok(125);
    }
    let result = async {
        if detached {
            println!("{id}");
            return Ok(0);
        }
        logs(engine, &["--follow", "--", id]).await?;
        wait_for_exit(engine, id).await
    }
    .await;
    if remove && (!detached || result.is_err()) {
        let removed = engine
            .request(Method::DELETE, &["containers", id], &[("force", "1")], None)
            .await;
        if result.is_ok() {
            removed?;
        }
    }
    result
}

pub(super) fn parse_restart_policy(value: &str) -> Result<Value, String> {
    let (name, retries) = match value.split_once(':') {
        Some((name, count)) => (
            name,
            count
                .parse::<u64>()
                .map_err(|_| format!("invalid restart retry count in {value:?}"))?,
        ),
        None => (value, 0),
    };
    if !matches!(name, "" | "no" | "always" | "unless-stopped" | "on-failure") {
        return Err(format!("unsupported restart policy: {value}"));
    }
    if retries > 0 && name != "on-failure" {
        return Err(format!(
            "restart retry count is only valid with on-failure: {value}"
        ));
    }
    Ok(json!({
        "Name": if name.is_empty() { "no" } else { name },
        "MaximumRetryCount": retries,
    }))
}

fn parse_mount(input: &str) -> Result<Value, String> {
    let mut kind = "volume";
    let mut source = None;
    let mut target = None;
    let mut read_only = false;
    let mut no_copy = false;
    for field in input.split(',') {
        match field.split_once('=') {
            Some(("type", value @ ("bind" | "volume"))) => kind = value,
            Some(("source" | "src", value)) => source = Some(value),
            Some(("target" | "destination" | "dst", value)) => target = Some(value),
            Some(("readonly" | "ro", "true")) => read_only = true,
            Some(("readonly" | "ro", "false")) => read_only = false,
            Some(("volume-nocopy", "true")) => no_copy = true,
            Some(("volume-nocopy", "false")) => no_copy = false,
            None if matches!(field, "readonly" | "ro") => read_only = true,
            None if field == "volume-nocopy" => no_copy = true,
            _ => return Err(format!("unsupported mount option: {field}")),
        }
    }
    mount_spec(
        kind,
        source.ok_or("mount requires a source")?,
        target.ok_or("mount requires a target")?,
        read_only,
        no_copy,
    )
}

fn parse_short_mount(input: &str) -> Result<Value, String> {
    let split = input.split(':').collect::<Vec<_>>();
    let (source, target, read_only) = match split.as_slice() {
        [source, target] | [source, target, "rw"] => (*source, *target, false),
        [source, target, "ro"] => (*source, *target, true),
        _ => return Err("volume syntax is source:target[:ro|rw]".into()),
    };
    mount_spec(
        if source.starts_with('/') {
            "bind"
        } else {
            "volume"
        },
        source,
        target,
        read_only,
        false,
    )
}

fn mount_spec(
    kind: &str,
    source: &str,
    target: &str,
    read_only: bool,
    no_copy: bool,
) -> Result<Value, String> {
    if source.is_empty()
        || !target.starts_with('/')
        || (kind == "bind" && (!source.starts_with('/') || no_copy))
    {
        return Err("invalid mount source, target or options".into());
    }
    let mut mount =
        json!({"Type": kind, "Source": source, "Target": target, "ReadOnly": read_only});
    if kind == "volume" {
        mount["VolumeOptions"] = json!({"NoCopy": no_copy});
    }
    Ok(mount)
}

fn process_config(flags: &Flags<'_>, command: &[&str]) -> Value {
    let mut config = json!({});
    if !command.is_empty() {
        config["Cmd"] = json!(command);
    }
    let environment: Vec<_> = flags
        .0
        .iter()
        .filter_map(|(name, value)| matches!(*name, "--env" | "-e").then_some(*value).flatten())
        .map(|entry| {
            if !entry.contains('=')
                && let Ok(value) = std::env::var(entry)
            {
                format!("{entry}={value}")
            } else {
                entry.to_owned()
            }
        })
        .collect();
    if !environment.is_empty() {
        config["Env"] = json!(environment);
    }
    if let Some(directory) = flags.value("--workdir", "-w") {
        config["WorkingDir"] = json!(directory);
    }
    if let Some(user) = flags.value("--user", "-u") {
        config["User"] = json!(user);
    }
    config
}

pub(super) async fn wait_for_exit(engine: &Client, id: &str) -> Result<u8, String> {
    let result = engine
        .json(Method::POST, &["containers", id, "wait"], &[], None)
        .await?;
    exit_status(&result, "StatusCode")
}

fn exit_status(result: &Value, field: &str) -> Result<u8, String> {
    if let Some(message) = result["Error"]["Message"].as_str() {
        return Err(message.into());
    }
    result[field]
        .as_u64()
        .and_then(|code| u8::try_from(code).ok())
        .ok_or_else(|| "missing or invalid process exit status".into())
}

pub(super) async fn exec(engine: &Client, args: &[&str]) -> Result<u8, String> {
    let (flags, arguments) = process_options(
        args,
        &["--env", "-e", "--workdir", "-w", "--user", "-u"],
        &["--detach", "-d"],
    )?;
    let [container, command @ ..] = arguments else {
        return Err("exec requires a container and command".into());
    };
    if command.is_empty() {
        return Err("exec requires a command".into());
    }
    let detached = flags.has("--detach", "-d");
    let mut config = process_config(&flags, command);
    config["AttachStdout"] = json!(!detached);
    config["AttachStderr"] = json!(!detached);
    let created = engine
        .json(
            Method::POST,
            &["containers", container, "exec"],
            &[],
            Some(&config),
        )
        .await?;
    let id = text(&created["Id"]);
    if id.is_empty() {
        return Err("engine response is missing an exec ID".into());
    }
    let config = json!({"Detach": detached, "Tty": false});
    if detached {
        engine
            .request(Method::POST, &["exec", id, "start"], &[], Some(&config))
            .await?;
        return Ok(0);
    }
    let response = engine
        .request(Method::POST, &["exec", id, "start"], &[], Some(&config))
        .await?;
    compose::write_stream(response.into_body()).await?;
    exit_status(&engine.get_json(&["exec", id, "json"]).await?, "ExitCode")
}

async fn pull(engine: &Client, options: &[&str]) -> Result<(), String> {
    let (flags, operands) = options_and_operands(options, &["--platform"], &[])?;
    let [image] = operands.as_slice() else {
        return Err("pull requires one image".into());
    };
    let result = pull_image(engine, image, flags.value("--platform", "--platform")).await?;
    for line in result.lines() {
        let progress: Value = serde_json::from_str(line)
            .map_err(|error| format!("invalid pull progress: {error}"))?;
        if let Some(message) = progress["error"].as_str() {
            return Err(message.into());
        }
        if let Some(status) = progress["status"].as_str() {
            println!("{status}");
        }
    }
    Ok(())
}

pub(super) async fn pull_image(
    engine: &Client,
    image: &str,
    platform: Option<&str>,
) -> Result<String, String> {
    let mut query = vec![("fromImage", image)];
    if let Some(platform) = platform {
        query.push(("platform", platform));
    }
    let response = engine
        .request(Method::POST, &["images", "create"], &query, None)
        .await?;
    let bytes = response
        .into_body()
        .collect()
        .await
        .map_err(|error| error.to_string())?
        .to_bytes();
    std::str::from_utf8(&bytes)
        .map(str::to_owned)
        .map_err(|error| error.to_string())
}

async fn remove_images(engine: &Client, options: &[&str]) -> Result<(), String> {
    let (flags, ids) = options_and_operands(options, &[], &["--force", "-f", "--no-prune"])?;
    if ids.is_empty() {
        return Err("image rm requires an image".into());
    }
    let force = if flags.has("--force", "-f") { "1" } else { "0" };
    for id in ids {
        let response = engine
            .json(Method::DELETE, &["images", id], &[("force", force)], None)
            .await?;
        for row in array(&response)? {
            for (key, value) in row.as_object().into_iter().flatten() {
                println!("{key}: {}", text(value));
            }
        }
    }
    Ok(())
}

async fn tag(engine: &Client, args: &[&str]) -> Result<(), String> {
    let (_, operands) = options_and_operands(args, &[], &[])?;
    let [source, destination] = operands.as_slice() else {
        return Err("tag requires a source and a target image".into());
    };
    engine
        .request(
            Method::POST,
            &["images", source, "tag"],
            &[("repo", destination)],
            None,
        )
        .await?;
    Ok(())
}

async fn save(engine: &Client, args: &[&str]) -> Result<(), String> {
    let (flags, images) = options_and_operands(args, &["--output", "-o"], &[])?;
    if images.is_empty() {
        return Err("save requires at least one image".into());
    }
    let query: Vec<_> = images.iter().map(|image| ("names", *image)).collect();
    let response = engine
        .request(Method::GET, &["images", "get"], &query, None)
        .await?;
    let mut body = response.into_body();
    if let Some(path) = flags.value("--output", "-o") {
        let path = std::path::Path::new(path);
        let directory = path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let mut file =
            tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
        write_payload(&mut body, file.as_file_mut()).await?;
        file.persist(path).map_err(|error| error.to_string())?;
    } else {
        write_payload(&mut body, &mut io::stdout().lock()).await?;
    }
    Ok(())
}

async fn write_payload(
    body: &mut hyper::body::Incoming,
    output: &mut impl Write,
) -> Result<(), String> {
    while let Some(frame) = body.frame().await {
        if let Ok(data) = frame.map_err(|error| error.to_string())?.into_data() {
            output.write_all(&data).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

pub(super) struct Flags<'a>(Vec<(&'a str, Option<&'a str>)>);

impl<'a> Flags<'a> {
    pub(super) fn value(&self, long: &str, short: &str) -> Option<&'a str> {
        self.0
            .iter()
            .rev()
            .find(|(name, _)| *name == long || *name == short)
            .and_then(|(_, value)| *value)
    }
    pub(super) fn has(&self, long: &str, short: &str) -> bool {
        self.0
            .iter()
            .any(|(name, _)| *name == long || *name == short)
    }
}

pub(super) fn options_and_operands<'a>(
    args: &[&'a str],
    values: &[&str],
    switches: &[&str],
) -> Result<(Flags<'a>, Vec<&'a str>), String> {
    let mut flags = Flags(Vec::new());
    let mut operands = Vec::new();
    let mut cursor = args.iter().copied();
    while let Some(arg) = cursor.next() {
        if arg == "--" {
            operands.extend(cursor);
            break;
        }
        if !arg.starts_with('-') {
            operands.push(arg);
            continue;
        }
        parse_flag(arg, &mut cursor, values, switches, &mut flags)?;
    }
    Ok((flags, operands))
}

fn process_options<'a, 'b>(
    args: &'b [&'a str],
    values: &[&str],
    switches: &[&str],
) -> Result<(Flags<'a>, &'b [&'a str]), String> {
    let mut flags = Flags(Vec::new());
    let mut cursor = args.iter().copied();
    loop {
        let rest = cursor.len();
        let Some(arg) = cursor.next() else {
            return Ok((flags, &[]));
        };
        if arg == "--" {
            return Ok((flags, &args[args.len() - rest + 1..]));
        }
        if !arg.starts_with('-') {
            return Ok((flags, &args[args.len() - rest..]));
        }
        parse_flag(arg, &mut cursor, values, switches, &mut flags)?;
    }
}

fn parse_flag<'a>(
    arg: &'a str,
    cursor: &mut impl Iterator<Item = &'a str>,
    values: &[&str],
    switches: &[&str],
    flags: &mut Flags<'a>,
) -> Result<(), String> {
    let (flag, inline) = arg
        .split_once('=')
        .map_or((arg, None), |(name, value)| (name, Some(value)));
    if values.contains(&flag) {
        let value = inline
            .or_else(|| cursor.next())
            .ok_or_else(|| format!("missing value for {flag}"))?;
        flags.0.push((flag, Some(value)));
    } else if inline.is_none() && switches.contains(&flag) {
        flags.0.push((flag, None));
    } else if inline.is_none()
        && matches!(flag, "-aq" | "-qa")
        && switches.contains(&"-a")
        && switches.contains(&"-q")
    {
        flags.0.extend([("-a", None), ("-q", None)]);
    } else {
        return Err(format!("unsupported option: {arg}"));
    }
    Ok(())
}

fn no_operands(operands: &[&str]) -> Result<(), String> {
    if operands.is_empty() {
        Ok(())
    } else {
        Err(format!("unexpected argument: {}", operands[0]))
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn array(value: &Value) -> Result<&[Value], String> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "engine response is not a list".into())
}

fn formatted(value: &Value, format: Option<&str>) -> Result<(), String> {
    let Some(mut format) = format else {
        println!("{value:#}");
        return Ok(());
    };
    let mut output = String::new();
    while let Some((literal, expression)) = format.split_once("{{") {
        output.push_str(literal);
        let (expression, rest) = expression
            .split_once("}}")
            .ok_or("unterminated output template")?;
        let expression = expression.trim();
        let (json, fields) = expression
            .strip_prefix("json ")
            .map_or((false, expression), |fields| (true, fields.trim()));
        let field = template_value(value, fields)?;
        if !json && let Some(text) = field.as_str() {
            output.push_str(text);
        } else {
            output.push_str(&field.to_string());
        }
        format = rest;
    }
    output.push_str(format);
    println!("{output}");
    Ok(())
}

fn template_value<'a>(value: &'a Value, input: &str) -> Result<&'a Value, String> {
    if let Some(expression) = input.strip_prefix("(index ") {
        let (index, path) = expression
            .split_once(')')
            .ok_or("invalid indexed output field")?;
        return field_path(index_value(value, index)?, path.trim());
    }
    if let Some(expression) = input.strip_prefix("index ") {
        return index_value(value, expression);
    }
    field_path(value, input)
}

fn index_value<'a>(value: &'a Value, expression: &str) -> Result<&'a Value, String> {
    let (path, key) = expression
        .trim()
        .split_once(char::is_whitespace)
        .ok_or("index requires a field path and a key")?;
    let value = field_path(value, path)?;
    let key = key.trim();
    if let Ok(index) = key.parse::<usize>() {
        return Ok(&value[index]);
    }
    let key = serde_json::from_str::<String>(key)
        .map_err(|_| "index key must be a number or quoted string")?;
    Ok(&value[&key])
}

fn field_path<'a>(value: &'a Value, fields: &str) -> Result<&'a Value, String> {
    let fields = fields
        .strip_prefix('.')
        .ok_or("output templates support field paths, index and json")?;
    if fields.is_empty() {
        Ok(value)
    } else {
        Ok(fields.split('.').fold(value, |value, field| &value[field]))
    }
}
