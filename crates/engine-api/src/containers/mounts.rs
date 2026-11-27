use rdocker_runtime::bundle::BindMount;
use rdocker_state::Store;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

use crate::volumes;

struct ContainerMount {
    bind: BindMount,
    volume: Option<String>,
}

pub(super) fn resolve(host: &Value, root: &Path, store: &Store) -> Result<Vec<BindMount>, String> {
    let parsed = parse(host, Some(root))?;
    for mount in &parsed {
        if let Some(name) = &mount.volume
            && store
                .local_volume(name)
                .map_err(|_| "unable to read volume metadata")?
                .is_none()
        {
            return Err(format!("no such volume: {name}"));
        }
        mount
            .bind
            .check_source()
            .map_err(|error| error.to_string())?;
    }
    Ok(parsed.into_iter().map(|mount| mount.bind).collect())
}

fn parse(host: &Value, root: Option<&Path>) -> Result<Vec<ContainerMount>, String> {
    let mut binds = Vec::new();
    for entry in entries(host, "Binds")? {
        let entry = entry.as_str().ok_or("Binds must contain strings")?;
        let fields: Vec<_> = entry.split(':').collect();
        let (source, target, read_only) = match fields.as_slice() {
            [source, target] | [source, target, "rw"] => (*source, *target, false),
            [source, target, "ro"] => (*source, *target, true),
            _ => return Err("only binds in source:target[:ro|rw] form are supported".into()),
        };
        let bind = BindMount::new(source, target, read_only).map_err(|error| error.to_string())?;
        binds.push(ContainerMount { bind, volume: None });
    }
    for entry in entries(host, "Mounts")? {
        let source = entry["Source"].as_str().ok_or("mount requires Source")?;
        let target = entry["Target"].as_str().ok_or("mount requires Target")?;
        let read_only = entry
            .get("ReadOnly")
            .map_or(Some(false), Value::as_bool)
            .ok_or("mount ReadOnly must be a boolean")?;
        let mount = match entry["Type"].as_str() {
            Some("bind") => {
                check_bind_options(entry)?;
                let bind =
                    BindMount::new(source, target, read_only).map_err(|error| error.to_string())?;
                ContainerMount { bind, volume: None }
            }
            Some("volume") => {
                if !volumes::valid_name(source) {
                    return Err("named volume requires a valid Source".into());
                }
                let options = entry["VolumeOptions"]
                    .as_object()
                    .ok_or("named volumes require volume-nocopy")?;
                if options.get("NoCopy").and_then(Value::as_bool) != Some(true)
                    || options.len() != 1
                {
                    return Err(
                        "named volumes currently require volume-nocopy without other options"
                            .into(),
                    );
                }
                let root = root.ok_or("volume storage is unavailable")?;
                let path = volumes::mountpoint(root, source);
                let host = path.to_str().ok_or("volume path must be UTF-8")?;
                let bind =
                    BindMount::new(host, target, read_only).map_err(|error| error.to_string())?;
                ContainerMount {
                    bind,
                    volume: Some(source.into()),
                }
            }
            _ => {
                return Err(
                    "only bind and local named volume mounts are currently supported".into(),
                );
            }
        };
        binds.push(mount);
    }
    let mut destinations = BTreeSet::new();
    for bind in &binds {
        if !destinations.insert(bind.bind.destination()) {
            return Err(format!(
                "duplicate mount target {:?}",
                bind.bind.destination()
            ));
        }
    }
    Ok(binds)
}

pub(super) fn inspect(config: &Value, volume_root: Option<&Path>) -> Vec<Value> {
    let Ok(mounts) = parse(&config["HostConfig"], volume_root) else {
        return Vec::new();
    };
    mounts
        .iter()
        .map(|mount| {
            let mut description = json!({
                "Source": mount.bind.source(), "Destination": mount.bind.destination(),
                "RW": !mount.bind.read_only(), "Propagation": "rprivate",
            });
            if let Some(volume) = &mount.volume {
                description["Type"] = json!("volume");
                description["Name"] = json!(volume);
                description["Driver"] = json!("local");
            } else {
                description["Type"] = json!("bind");
            }
            description
        })
        .collect()
}

fn check_bind_options(entry: &Value) -> Result<(), String> {
    let options = match entry.get("BindOptions") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(options)) => options,
        _ => return Err("BindOptions must be an object".into()),
    };
    for (key, value) in options {
        let supported = match key.as_str() {
            "Propagation" => matches!(value.as_str(), Some("" | "rprivate")),
            "NonRecursive"
            | "CreateMountpoint"
            | "ReadOnlyNonRecursive"
            | "ReadOnlyForceRecursive" => value.as_bool() == Some(false),
            _ => false,
        };
        if !supported {
            return Err(format!("bind option {key} is not supported"));
        }
    }
    Ok(())
}

fn entries<'a>(config: &'a Value, field: &str) -> Result<&'a [Value], String> {
    match config.get(field) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(values)) => Ok(values),
        _ => Err(format!("{field} must be an array")),
    }
}
