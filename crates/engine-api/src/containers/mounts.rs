use rdocker_runtime::bundle::BindMount;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(super) fn binds(host: &Value) -> Result<Vec<BindMount>, String> {
    let mut binds = Vec::new();
    for entry in entries(host, "Binds")? {
        let entry = entry.as_str().ok_or("Binds must contain strings")?;
        let fields: Vec<_> = entry.split(':').collect();
        let (source, target, read_only) = match fields.as_slice() {
            [source, target] | [source, target, "rw"] => (*source, *target, false),
            [source, target, "ro"] => (*source, *target, true),
            _ => return Err("only binds in source:target[:ro|rw] form are supported".into()),
        };
        binds.push(BindMount::new(source, target, read_only).map_err(|error| error.to_string())?);
    }
    for entry in entries(host, "Mounts")? {
        if entry["Type"].as_str() != Some("bind") {
            return Err("only bind mounts are currently supported".into());
        }
        let source = entry["Source"]
            .as_str()
            .ok_or("bind mount requires Source")?;
        let target = entry["Target"]
            .as_str()
            .ok_or("bind mount requires Target")?;
        let options = match entry.get("BindOptions") {
            None | Some(Value::Null) => None,
            Some(Value::Object(options)) => Some(options),
            _ => return Err("BindOptions must be an object".into()),
        };
        for (key, value) in options.into_iter().flatten() {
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
        let read_only = entry
            .get("ReadOnly")
            .map_or(Some(false), Value::as_bool)
            .ok_or("bind ReadOnly must be a boolean")?;
        binds.push(BindMount::new(source, target, read_only).map_err(|error| error.to_string())?);
    }
    let mut destinations = BTreeSet::new();
    for bind in &binds {
        if !destinations.insert(bind.destination()) {
            return Err(format!("duplicate bind target {:?}", bind.destination()));
        }
    }
    Ok(binds)
}

pub(super) fn inspect(config: &Value) -> Vec<Value> {
    let Ok(mounts) = binds(&config["HostConfig"]) else {
        return Vec::new();
    };
    mounts
        .iter()
        .map(|mount| {
            json!({
                "Type": "bind", "Source": mount.source(), "Destination": mount.destination(),
                "RW": !mount.read_only(), "Propagation": "rprivate",
            })
        })
        .collect()
}

fn entries<'a>(config: &'a Value, field: &str) -> Result<&'a [Value], String> {
    match config.get(field) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(values)) => Ok(values),
        _ => Err(format!("{field} must be an array")),
    }
}
