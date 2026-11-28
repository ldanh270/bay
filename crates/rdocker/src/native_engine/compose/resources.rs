use hyper::{Method, StatusCode};
use rdocker_compose::Project;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

use super::{Client, NATIVE, PROJECT};

pub(super) struct Resource {
    pub name: String,
    pub external: bool,
    labels: Map<String, Value>,
}

pub(super) fn read(project: &Project, kind: &str) -> Result<BTreeMap<String, Resource>, String> {
    project
        .resources(kind)
        .map(|(key, config)| {
            let name = config
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{kind}.{key} requires a name"))?;
            let external = config.get("external").and_then(Value::as_bool) == Some(true);
            let driver = if kind == "networks" {
                "bridge"
            } else {
                "local"
            };
            let mut labels = Map::new();
            for (field, value) in config {
                match field.as_str() {
                    "name" | "external" => {}
                    "driver" if value == driver || external => {}
                    "ipam" if value.as_object().is_some_and(Map::is_empty) => {}
                    "labels" => {
                        labels = value
                            .as_object()
                            .ok_or_else(|| format!("{kind}.{key}.labels requires a mapping"))?
                            .clone();
                    }
                    _ => return Err(format!("unsupported {kind}.{key}.{field}")),
                }
            }
            if !external {
                labels.insert(PROJECT.into(), json!(project.name));
                labels.insert(NATIVE.into(), json!("1"));
                let prefix = if kind == "networks" {
                    "network"
                } else {
                    "volume"
                };
                labels.insert(format!("com.docker.compose.{prefix}"), json!(key));
            }
            Ok((
                key.into(),
                Resource {
                    name: name.into(),
                    external,
                    labels,
                },
            ))
        })
        .collect()
}

impl Resource {
    pub async fn ensure(&self, engine: &Client, kind: &str) -> Result<(), String> {
        if let Some(existing) = self.inspect(engine, kind).await? {
            return self.check_owner(kind, &existing);
        }
        if self.external {
            return Err(format!(
                "external {kind} resource {:?} was not found",
                self.name
            ));
        }
        let driver = if kind == "networks" {
            "bridge"
        } else {
            "local"
        };
        let request = json!({"Name": self.name, "Driver": driver, "Labels": self.labels});
        match engine
            .request(Method::POST, &[kind, "create"], &[], Some(&request))
            .await
        {
            Ok(_) => {}
            Err(error) if error.status == Some(StatusCode::CONFLICT) => {}
            Err(error) => return Err(error.into()),
        }
        let existing = self
            .inspect(engine, kind)
            .await?
            .ok_or_else(|| format!("{kind} {:?} disappeared during creation", self.name))?;
        self.check_owner(kind, &existing)
    }

    pub async fn remove(&self, engine: &Client, kind: &str) -> Result<(), String> {
        if self.external {
            return Ok(());
        }
        let Some(existing) = self.inspect(engine, kind).await? else {
            return Ok(());
        };
        self.check_owner(kind, &existing)?;
        engine
            .request(Method::DELETE, &[kind, &self.name], &[], None)
            .await?;
        Ok(())
    }

    async fn inspect(&self, engine: &Client, kind: &str) -> Result<Option<Value>, String> {
        match engine
            .request(Method::GET, &[kind, &self.name], &[], None)
            .await
        {
            Ok(response) => super::super::client::decode(response).await.map(Some),
            Err(error) if error.status == Some(StatusCode::NOT_FOUND) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn check_owner(&self, kind: &str, value: &Value) -> Result<(), String> {
        if self.external
            || (value["Labels"][PROJECT] == self.labels[PROJECT] && value["Labels"][NATIVE] == "1")
        {
            return Ok(());
        }
        Err(format!(
            "{kind} resource {:?} is already owned outside this Compose project",
            self.name
        ))
    }
}

pub(super) fn network(
    service: &Map<String, Value>,
    name: &str,
    resources: &BTreeMap<String, Resource>,
    config: &mut Value,
) -> Result<Option<String>, String> {
    if let Some(mode) = service.get("network_mode") {
        if mode != "none" || service.contains_key("networks") {
            return Err(
                "only network_mode: none is supported with an explicit network mode".into(),
            );
        }
        config["HostConfig"]["NetworkMode"] = json!("none");
        return Ok(None);
    }
    let options = service
        .get("networks")
        .and_then(Value::as_object)
        .ok_or("service networks must be a mapping")?;
    let mut options = options.iter();
    let (key, endpoint) = options.next().ok_or("service requires a network")?;
    if options.next().is_some() {
        return Err("services can currently join one bridge network".into());
    }
    let resource = resources
        .get(key)
        .ok_or_else(|| format!("unknown network {key}"))?;
    let mut aliases = vec![name];
    if !endpoint.is_null() {
        let endpoint = endpoint
            .as_object()
            .ok_or("network attachment must be a mapping")?;
        for (option, value) in endpoint {
            if option != "aliases" {
                return Err(format!("unsupported network attachment option {option}"));
            }
            for alias in value.as_array().ok_or("aliases must be a list")? {
                aliases.push(alias.as_str().ok_or("network alias must be a string")?);
            }
        }
    }
    config["HostConfig"]["NetworkMode"] = json!(resource.name);
    config["NetworkingConfig"] =
        json!({"EndpointsConfig": {(&resource.name): {"Aliases": aliases}}});
    Ok(Some(key.clone()))
}

pub(super) fn ports(value: &Value) -> Result<Value, String> {
    let mut ports: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for port in value.as_array().ok_or("ports must be a list")? {
        let target = port["target"]
            .as_u64()
            .filter(|target| (1..=65535).contains(target))
            .ok_or("port.target must be a single TCP/UDP port")?;
        let protocol = port["protocol"]
            .as_str()
            .filter(|value| matches!(*value, "tcp" | "udp"))
            .ok_or("only tcp and udp ports are supported")?;
        let binding = json!({"HostIp": port["host_ip"].as_str().unwrap_or_default(), "HostPort": port["published"].as_str().unwrap_or_default()});
        ports
            .entry(format!("{target}/{protocol}"))
            .or_default()
            .push(binding);
    }
    Ok(json!(ports))
}

pub(super) fn mounts(
    value: &Value,
    resources: &BTreeMap<String, Resource>,
    used: &mut BTreeSet<String>,
) -> Result<Vec<Value>, String> {
    let mounts = value.as_array().ok_or("volumes must be a list")?;
    let mut result = Vec::with_capacity(mounts.len());
    for mount in mounts {
        let fields = mount.as_object().ok_or("invalid volume entry")?;
        let target = mount["target"]
            .as_str()
            .filter(|path| path.starts_with('/'))
            .ok_or("mount requires an absolute target")?;
        let read_only = fields
            .get("read_only")
            .map_or(Some(false), Value::as_bool)
            .ok_or("mount read_only must be a boolean")?;
        let entry = match mount["type"].as_str() {
            Some("bind") => {
                allowed(fields, &["type", "source", "target", "read_only", "bind"])?;
                if let Some(bind) = fields.get("bind") {
                    for (option, value) in
                        bind.as_object().ok_or("bind options must be a mapping")?
                    {
                        match option.as_str() {
                            "propagation" if value == "rprivate" => {}
                            "create_host_path" if value == false => {}
                            _ => return Err(format!("unsupported bind mount option: {option}")),
                        }
                    }
                }
                let source = mount["source"]
                    .as_str()
                    .filter(|path| path.starts_with('/'))
                    .ok_or("bind mount requires an absolute source")?;
                json!({"Type": "bind", "Source": source, "Target": target, "ReadOnly": read_only})
            }
            Some("volume") => {
                allowed(fields, &["type", "source", "target", "read_only", "volume"])?;
                let source = mount["source"]
                    .as_str()
                    .ok_or("anonymous volumes are not yet supported")?;
                let resource = resources
                    .get(source)
                    .ok_or_else(|| format!("unknown volume {source}"))?;
                used.insert(source.into());
                let options = fields.get("volume").map(Value::as_object);
                let no_copy = if let Some(options) = options {
                    let options = options.ok_or("volume options must be a mapping")?;
                    allowed(options, &["nocopy"])?;
                    options
                        .get("nocopy")
                        .map_or(Some(false), Value::as_bool)
                        .ok_or("volume.nocopy must be a boolean")?
                } else {
                    false
                };
                json!({"Type": "volume", "Source": resource.name, "Target": target, "ReadOnly": read_only, "VolumeOptions": { "NoCopy": no_copy }})
            }
            _ => return Err("mount type must be bind or volume".into()),
        };
        result.push(entry);
    }
    Ok(result)
}

pub(super) fn file_mounts(
    value: &Value,
    project: &Project,
    kind: &str,
) -> Result<Vec<Value>, String> {
    let resources: BTreeMap<_, _> = project.resources(kind).collect();
    let volume_list = value
        .as_array()
        .ok_or_else(|| format!("{kind} must be a list"))?;
    let directory = if kind == "secrets" {
        "/run/secrets"
    } else {
        ""
    };
    volume_list
        .iter()
        .map(|attachment| {
            let (source, target) = match attachment {
                Value::String(source) => (source.as_str(), None),
                Value::Object(fields) => {
                    allowed(fields, &["source", "target"])?;
                    let source = fields
                        .get("source")
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("{kind} attachment requires a source"))?;
                    let target = match fields.get("target") {
                        Some(value) => Some(
                            value
                                .as_str()
                                .ok_or_else(|| format!("{kind} target must be a path"))?,
                        ),
                        None => None,
                    };
                    (source, target)
                }
                _ => return Err(format!("invalid {kind} attachment")),
            };
            let resource = resources
                .get(source)
                .ok_or_else(|| format!("unknown {kind} resource {source}"))?;
            allowed(resource, &["name", "file"])?;
            let path = resource
                .get("file")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{kind}.{source} requires a local file"))?;
            if !std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file()) {
                return Err(format!(
                    "{kind}.{source} does not resolve to a regular file"
                ));
            }
            let target = target.unwrap_or(source);
            if target.is_empty() || target.split('/').any(|part| matches!(part, "." | "..")) {
                return Err(format!("invalid {kind} target"));
            }
            let target = if target.starts_with('/') {
                target.into()
            } else {
                format!("{directory}/{target}")
            };
            Ok(json!({"Type": "bind", "Source": path, "Target": target, "ReadOnly": true}))
        })
        .collect()
}

fn allowed(fields: &Map<String, Value>, names: &[&str]) -> Result<(), String> {
    if let Some(field) = fields.keys().find(|field| !names.contains(&field.as_str())) {
        return Err(format!("unsupported mount field: {field}"));
    }
    Ok(())
}
