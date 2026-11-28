use std::path::Path;

use serde_json::{Map, Value, json};

use crate::interpolate::Environment;
use crate::load::{clean_path, read_env_file};

type Object = Map<String, Value>;

pub(crate) fn file(
    model: &mut Object,
    base: &Path,
    environment: &Environment,
) -> Result<(), String> {
    model.remove("version");
    for key in model.keys() {
        if !matches!(
            key.as_str(),
            "name" | "services" | "networks" | "volumes" | "configs" | "secrets" | "include"
        ) && !key.starts_with("x-")
        {
            return Err(format!("unsupported Compose top-level field {key:?}"));
        }
    }
    for kind in ["configs", "secrets"] {
        if let Some(resources) = model.get_mut(kind) {
            for resource in object_mut(resources, kind)?.values_mut() {
                if let Some(file) = resource.get_mut("file") {
                    let path = file
                        .as_str()
                        .ok_or_else(|| format!("{kind}.file must be a path"))?;
                    *file = json!(clean_path(&base.join(path)).to_string_lossy());
                }
            }
        }
    }
    let Some(services) = model.get_mut("services") else {
        return Ok(());
    };
    for (name, service) in object_mut(services, "services")? {
        let result = object_mut(service, "service")
            .and_then(|service| service_file(service, base, environment));
        result.map_err(|error| format!("services.{name}: {error}"))?;
    }
    Ok(())
}

fn service_file(
    service: &mut Object,
    base: &Path,
    environment: &Environment,
) -> Result<(), String> {
    if let Some(inheritance) = service.get_mut("extends") {
        if let Some(name) = inheritance.as_str() {
            *inheritance = json!({"service": name});
        }
        if let Some(path) = object_mut(inheritance, "extends")?.get_mut("file") {
            let absolute =
                clean_path(&base.join(path.as_str().ok_or("extends.file must be a string")?));
            *path = Value::String(absolute.to_string_lossy().into_owned());
        }
    }
    for key in ["command", "entrypoint"] {
        if let Some(value) = service.get_mut(key).filter(|value| value.is_string()) {
            let words = shlex::split(value.as_str().unwrap_or_default())
                .ok_or_else(|| format!("invalid quoting in {key}"))?;
            *value = json!(words);
        }
    }
    for field in ["environment", "labels"] {
        if let Some(value) = service.get_mut(field) {
            *value = Value::Object(key_values(value, field, environment)?);
        }
    }
    if let Some(files) = service.get_mut("env_file") {
        if files.is_string() {
            *files = Value::Array(vec![std::mem::take(files)]);
        }
        for file in files
            .as_array_mut()
            .ok_or("env_file must be a path or list")?
        {
            if let Some(path) = file.as_str() {
                *file = json!({"path": path});
            }
            let entry = object_mut(file, "env_file entry")?;
            if entry.get("format").is_some() {
                return Err("env_file.format is not supported by rdocker compose".into());
            }
            let path = entry.get_mut("path").ok_or("env_file requires path")?;
            let absolute =
                clean_path(&base.join(path.as_str().ok_or("env_file.path must be a string")?));
            *path = Value::String(absolute.to_string_lossy().into_owned());
        }
    }
    if let Some(build) = service.get_mut("build") {
        if let Some(context) = build.as_str() {
            *build = json!({"context": context});
        }
        let build = object_mut(build, "build")?;
        let context = build
            .get("context")
            .map_or(Some("."), Value::as_str)
            .ok_or("build.context must be a string")?;
        if context.contains("://") || context.starts_with("git@") {
            return Err("remote build.context is not supported by rdocker compose".into());
        }
        let context = clean_path(&base.join(context));
        build.insert(
            "context".into(),
            Value::String(context.to_string_lossy().into_owned()),
        );
        if !build.contains_key("dockerfile_inline") {
            build.entry("dockerfile").or_insert(json!("Dockerfile"));
        }
    }
    if let Some(mounts) = service.get_mut("volumes") {
        let mounts = mounts.as_array_mut().ok_or("volumes must be a list")?;
        for mount in mounts {
            normalize_mount(mount, base)?;
        }
    }
    if let Some(ports) = service.get_mut("ports") {
        for port in ports.as_array_mut().ok_or("ports must be a list")? {
            normalize_port(port)?;
        }
    }
    if let Some(networks) = service.get_mut("networks") {
        if let Value::Array(values) = networks {
            let mut map = Map::new();
            for name in values {
                let name = name.as_str().ok_or("network name must be a string")?;
                map.insert(name.into(), Value::Null);
            }
            *networks = Value::Object(map);
        }
        object_mut(networks, "networks")?;
    }
    if let Some(dependencies) = service.get_mut("depends_on") {
        if let Value::Array(names) = dependencies {
            let mut map = Map::new();
            for name in names {
                let name = name.as_str().ok_or("dependency name must be a string")?;
                map.insert(
                    name.into(),
                    json!({"condition": "service_started", "required": true}),
                );
            }
            *dependencies = Value::Object(map);
        }
        for dependency in object_mut(dependencies, "depends_on")?.values_mut() {
            let dependency = object_mut(dependency, "dependency")?;
            dependency.entry("required").or_insert(json!(true));
        }
    }
    Ok(())
}

fn normalize_port(port: &mut Value) -> Result<(), String> {
    let shorthand = match port {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    if let Some(raw) = shorthand {
        let (address, protocol) = raw.split_once('/').unwrap_or((&raw, "tcp"));
        let (prefix, target) = address
            .rsplit_once(':')
            .map_or((None, address), |(prefix, target)| (Some(prefix), target));
        let target = target
            .parse::<u16>()
            .map_err(|_| "rdocker compose requires a single numeric target port")?;
        let mut output = json!({"mode": "ingress", "target": target, "protocol": protocol});
        if let Some(prefix) = prefix {
            let (host_ip, published) = prefix
                .rsplit_once(':')
                .map_or((None, prefix), |(host, published)| (Some(host), published));
            if !published.is_empty() {
                output["published"] = Value::String(published.into());
            }
            if let Some(host_ip) = host_ip.filter(|host_ip| !host_ip.is_empty()) {
                output["host_ip"] =
                    Value::String(host_ip.trim_start_matches('[').trim_end_matches(']').into());
            }
        }
        *port = output;
    } else {
        let fields = object_mut(port, "port")?;
        let valid_target = fields
            .get("target")
            .and_then(Value::as_u64)
            .is_some_and(|port| u16::try_from(port).is_ok());
        if !valid_target {
            return Err("port.target must be a numeric port".into());
        }
        if let Some(value) = fields.get_mut("published")
            && let Value::Number(number) = value
        {
            *value = Value::String(number.to_string());
        }
        fields.entry("mode").or_insert(json!("ingress"));
        fields.entry("protocol").or_insert(json!("tcp"));
    }
    Ok(())
}

fn normalize_mount(mount: &mut Value, base: &Path) -> Result<(), String> {
    if let Some(short) = mount.as_str() {
        let drive_prefix = usize::from(short.as_bytes().get(1) == Some(&b':')) * 2;
        let mut parts = short[drive_prefix..].splitn(3, ':');
        let first = parts.next().unwrap_or_default();
        *mount = if let Some(target) = parts.next() {
            let source = &short[..drive_prefix + first.len()];
            let source_path = Path::new(source);
            let bind = source_path.is_absolute() || source.starts_with(['.', '/', '\\']);
            let mut normalized = if bind {
                json!({"type": "bind", "source": source, "target": target, "bind": {}})
            } else {
                json!({"type": "volume", "source": source, "target": target, "volume": {}})
            };
            match parts.next() {
                None | Some("rw") => {}
                Some("ro") => normalized["read_only"] = Value::Bool(true),
                Some(mode) => {
                    return Err(format!(
                        "mount mode {mode:?} is not supported by rdocker compose"
                    ));
                }
            }
            normalized
        } else {
            json!({"type": "volume", "target": short, "volume": {}})
        };
    }
    let fields = object_mut(mount, "volume")?;
    let kind = fields
        .get("type")
        .and_then(Value::as_str)
        .ok_or("volume.type must be a string")?;
    if kind == "bind" {
        let source = fields
            .get_mut("source")
            .ok_or("bind mount requires a source")?;
        let path = Path::new(source.as_str().ok_or("bind source must be a string")?);
        *source = Value::String(clean_path(&base.join(path)).to_string_lossy().into_owned());
    }
    Ok(())
}

fn key_values(value: &Value, field: &str, environment: &Environment) -> Result<Object, String> {
    let mut values = Map::new();
    match value {
        Value::Array(entries) => {
            for entry in entries {
                let entry = entry
                    .as_str()
                    .ok_or_else(|| format!("{field} entries must be strings"))?;
                let (key, data) = entry
                    .split_once('=')
                    .map_or((entry, None), |(key, value)| (key, Some(value)));
                values.insert(key.into(), field_value(key, data, field, environment));
            }
        }
        Value::Object(fields) => {
            for (key, value) in fields {
                let data = match value {
                    Value::Null => None,
                    Value::String(text) => Some(text.clone()),
                    Value::Bool(_) | Value::Number(_) => Some(value.to_string()),
                    _ => return Err(format!("{field}.{key} must be a scalar")),
                };
                values.insert(
                    key.clone(),
                    field_value(key, data.as_deref(), field, environment),
                );
            }
        }
        _ => return Err(format!("{field} must be a list or mapping")),
    }
    Ok(values)
}

fn field_value(key: &str, value: Option<&str>, field: &str, environment: &Environment) -> Value {
    let value = value.or_else(|| {
        if field == "environment" {
            environment.get(key).map(String::as_str)
        } else {
            Some("")
        }
    });
    value.map_or(Value::Null, |value| Value::String(value.into()))
}

pub(crate) fn project(
    model: &mut Object,
    name: &str,
    profiles: &[&str],
    environment: &Environment,
) -> Result<(), String> {
    let services = model
        .get_mut("services")
        .ok_or("Compose file has no services")?;
    let services = object_mut(services, "services")?;
    let mut disabled = Vec::new();
    let mut default_network = false;
    for (name, service) in services.iter_mut() {
        let service = object_mut(service, name)?;
        if let Some(required) = service.get("profiles") {
            let required = required.as_array().ok_or("profiles must be a list")?;
            if !required.is_empty()
                && !profiles.contains(&"*")
                && !required.iter().any(|profile| {
                    profile
                        .as_str()
                        .is_some_and(|profile| profiles.contains(&profile))
                })
            {
                disabled.push(name.clone());
                continue;
            }
        }
        resolve_service_environment(service, environment)
            .map_err(|error| format!("services.{name}: {error}"))?;
        for field in ["command", "entrypoint"] {
            service.entry(field).or_insert(Value::Null);
        }
        if !service.contains_key("network_mode")
            && service
                .get("networks")
                .is_none_or(|networks| networks.as_object().is_some_and(Map::is_empty))
        {
            service.insert("networks".into(), json!({"default": null}));
        }
        default_network |= service
            .get("networks")
            .and_then(|networks| networks.get("default"))
            .is_some();
    }
    for name in disabled {
        services.remove(&name);
    }
    let service_names: Vec<_> = services.keys().cloned().collect();
    let available_networks = model
        .get("networks")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let available_volumes = model
        .get("volumes")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for service_name in service_names {
        let service = &model["services"][&service_name];
        if let Some(networks) = service.get("networks").and_then(Value::as_object) {
            for network in networks.keys() {
                if network != "default" && !available_networks.contains_key(network) {
                    return Err(format!(
                        "service {service_name} refers to undefined network {network}"
                    ));
                }
            }
        }
        if let Some(mounts) = service.get("volumes").and_then(Value::as_array) {
            for mount in mounts {
                if mount.get("type").and_then(Value::as_str) == Some("volume")
                    && let Some(volume) = mount.get("source").and_then(Value::as_str)
                    && !available_volumes.contains_key(volume)
                {
                    return Err(format!(
                        "service {service_name} refers to undefined volume {volume}"
                    ));
                }
            }
        }
    }
    if default_network {
        let networks = model.entry("networks").or_insert_with(|| json!({}));
        object_mut(networks, "networks")?
            .entry("default")
            .or_insert_with(|| json!({}));
    }
    for field in ["networks", "volumes", "configs", "secrets"] {
        if let Some(value) = model.get_mut(field) {
            for (key, resource) in object_mut(value, field)? {
                if resource.is_null() {
                    *resource = json!({});
                }
                let resource = object_mut(resource, field)?;
                let external = resource.get("external").and_then(Value::as_bool) == Some(true);
                resource.entry("name").or_insert_with(|| {
                    if external {
                        json!(key)
                    } else {
                        json!(format!("{name}_{key}"))
                    }
                });
                if field == "networks" && !external {
                    resource.entry("ipam").or_insert_with(|| json!({}));
                }
            }
        }
    }
    model.insert("name".into(), json!(name));
    Ok(())
}

fn resolve_service_environment(
    service: &mut Object,
    environment: &Environment,
) -> Result<(), String> {
    let Some(Value::Array(files)) = service.remove("env_file") else {
        return Ok(());
    };
    let mut lookup = environment.clone();
    let mut resolved = Map::new();
    let precedence = Environment::new();
    for file in files {
        let path = file
            .get("path")
            .and_then(Value::as_str)
            .ok_or("env_file requires a path")?;
        let required = file
            .get("required")
            .map_or(Some(true), Value::as_bool)
            .ok_or("env_file.required must be a boolean")?;
        for key in read_env_file(Path::new(path), &mut lookup, &precedence, required)? {
            if let Some(value) = lookup.get(&key) {
                resolved.insert(key, Value::String(value.clone()));
            }
        }
    }
    if let Some(Value::Object(overrides)) = service.remove("environment") {
        resolved.extend(overrides);
    }
    if !resolved.is_empty() {
        service.insert("environment".into(), Value::Object(resolved));
    }
    Ok(())
}

fn object_mut<'a>(value: &'a mut Value, field: &str) -> Result<&'a mut Object, String> {
    value
        .as_object_mut()
        .ok_or_else(|| format!("{field} must be a mapping"))
}
