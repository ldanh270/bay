mod gateway;

use axum::extract::{Path, State, rejection::JsonRejection};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rdocker_state::{AttachNetwork, EndpointRecord, NetworkRecord, RemoveNetwork, Store};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

use super::{Failure, failure, internal, invalid, random_id, respond, unsupported};
use crate::EngineState;

pub(super) use gateway::{connect_runtime, join_runtime, publish};
pub use gateway::{run_gateway, run_hook};

pub(super) const GATEWAY: Ipv4Addr = address(1);

const fn address(host: u8) -> Ipv4Addr {
    Ipv4Addr::new(10, 89, 0, host)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CreateNetwork {
    name: String,
    #[serde(default)]
    driver: String,
    #[serde(default)]
    labels: BTreeMap<String, String>,
}

pub(super) fn routes() -> Router<EngineState> {
    Router::new()
        .route("/networks", get(list))
        .route("/networks/create", post(create))
        .route("/networks/{name}", get(inspect).delete(remove))
}

async fn create(
    State(state): State<EngineState>,
    payload: Result<Json<Value>, JsonRejection>,
) -> Response {
    let response = (|| {
        let Json(value) = payload.map_err(|_| invalid("invalid network configuration"))?;
        let request: CreateNetwork = serde_json::from_value(value.clone())
            .map_err(|_| invalid("invalid network configuration"))?;
        if !valid_name(&request.name) {
            return Err(invalid("invalid network name"));
        }
        if !matches!(request.driver.as_str(), "" | "bridge")
            || ["EnableIPv6", "Internal", "Attachable", "Ingress"]
                .iter()
                .any(|key| value[key].as_bool() == Some(true))
            || nonempty_object(&value["Options"])
            || !value["IPAM"].is_null()
        {
            return Err(unsupported(
                "only the default local IPv4 bridge configuration is supported",
            ));
        }
        let id = random_id().map_err(|_| internal("unable to generate network ID"))?;
        if !state
            .store
            .create_network(&id, &request.name, &json!(request.labels).to_string())
            .map_err(|_| internal("unable to create network"))?
        {
            return Err(failure(
                StatusCode::CONFLICT,
                "network name is already in use",
            ));
        }
        Ok((StatusCode::CREATED, Json(json!({"Id": id, "Warning": ""}))).into_response())
    })();
    response.unwrap_or_else(respond)
}

async fn list(State(state): State<EngineState>) -> Response {
    match state.store.networks() {
        Ok(networks) => {
            Json(networks.into_iter().map(describe).collect::<Vec<_>>()).into_response()
        }
        Err(_) => respond(internal("unable to list networks")),
    }
}

async fn inspect(State(state): State<EngineState>, Path(name): Path<String>) -> Response {
    match state.store.network(&name) {
        Ok(Some(network)) => Json(describe(network)).into_response(),
        Ok(None) => respond(failure(
            StatusCode::NOT_FOUND,
            format!("No such network: {name}"),
        )),
        Err(_) => respond(internal("unable to inspect network")),
    }
}

async fn remove(State(state): State<EngineState>, Path(name): Path<String>) -> Response {
    match state.store.remove_network(&name) {
        Ok(RemoveNetwork::Removed) => StatusCode::NO_CONTENT.into_response(),
        Ok(RemoveNetwork::Missing) => respond(failure(
            StatusCode::NOT_FOUND,
            format!("No such network: {name}"),
        )),
        Ok(RemoveNetwork::InUse) => respond(failure(
            StatusCode::CONFLICT,
            "network has active endpoints",
        )),
        Err(_) => respond(internal("unable to remove network")),
    }
}

fn describe(network: NetworkRecord) -> Value {
    json!({"Id": network.id, "Name": network.name, "Driver": "bridge", "Scope": "local",
        "EnableIPv6": false, "Labels": serde_json::from_str::<Value>(&network.labels_json).unwrap_or_default(),
        "IPAM": {"Driver": "default", "Config": [{"Subnet": "10.89.0.0/24", "Gateway": GATEWAY.to_string()}]}})
}

fn valid_name(name: &str) -> bool {
    !matches!(name, "none" | "host" | "bridge" | "default") && crate::volumes::valid_name(name)
}

fn nonempty_object(value: &Value) -> bool {
    value.as_object().is_some_and(|entries| !entries.is_empty())
}

pub(super) struct RequestedNetwork {
    name: String,
    aliases: Vec<String>,
}

impl RequestedNetwork {
    pub(super) fn resolve(config: &Value) -> Result<Option<Self>, Failure> {
        let mode = config["HostConfig"]["NetworkMode"].as_str();
        let endpoints = &config["NetworkingConfig"]["EndpointsConfig"];
        let ports = ports(config)?;
        if mode == Some("none") {
            if nonempty_object(endpoints) || !ports.is_empty() {
                return Err(invalid(
                    "isolated containers cannot attach endpoints or publish ports",
                ));
            }
            return Ok(None);
        }
        let Some(name) = mode.filter(|name| valid_name(name)) else {
            return Err(unsupported(
                "select an existing named bridge or network mode none",
            ));
        };
        if endpoints
            .as_object()
            .is_some_and(|entries| entries.keys().any(|key| key != name))
        {
            return Err(unsupported(
                "only one network endpoint is supported per container",
            ));
        }
        let endpoint = &endpoints[name];
        if endpoint.as_object().is_some_and(|entries| {
            entries
                .iter()
                .any(|(key, value)| key != "Aliases" && !value.is_null())
        }) {
            return Err(unsupported(
                "only network aliases are supported for an endpoint",
            ));
        }
        let aliases: Vec<String> = if endpoint["Aliases"].is_null() {
            Vec::new()
        } else {
            serde_json::from_value(endpoint["Aliases"].clone())
                .map_err(|_| invalid("invalid network aliases"))?
        };
        if aliases.iter().any(|alias| {
            alias.len() > 253
                || alias.split('.').any(|label| {
                    label.is_empty()
                        || label.len() > 63
                        || !label
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                })
        }) {
            return Err(invalid("invalid network alias"));
        }
        Ok(Some(Self {
            name: name.to_owned(),
            aliases,
        }))
    }

    pub(super) fn attach(&self, store: &Store, id: &str) -> Result<EndpointRecord, Failure> {
        match store
            .attach_network(id, &self.name, &json!(self.aliases).to_string())
            .map_err(|_| internal("unable to allocate network endpoint"))?
        {
            AttachNetwork::Attached(endpoint) => Ok(endpoint),
            AttachNetwork::Missing => Err(failure(
                StatusCode::NOT_FOUND,
                format!("No such network: {}", self.name),
            )),
            AttachNetwork::Full => Err(failure(
                StatusCode::CONFLICT,
                "network has no free addresses",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Protocol {
    Tcp,
    Udp,
}

impl Protocol {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Port {
    host_ip: Ipv4Addr,
    host: u16,
    container: u16,
    protocol: Protocol,
}

pub(super) fn ports(config: &Value) -> Result<Vec<Port>, Failure> {
    let bindings = &config["HostConfig"]["PortBindings"];
    if bindings.is_null() {
        return Ok(Vec::new());
    }
    let mut ports = Vec::new();
    for (name, list) in bindings
        .as_object()
        .ok_or_else(|| invalid("invalid port bindings"))?
    {
        let Some((container, protocol)) = name.split_once('/') else {
            return Err(invalid("expected a port in the form PORT/tcp or PORT/udp"));
        };
        let protocol = match protocol {
            "tcp" => Protocol::Tcp,
            "udp" => Protocol::Udp,
            _ => {
                return Err(unsupported(
                    "only TCP and UDP port publication are supported",
                ));
            }
        };
        let container = parse_port(container)?;
        for binding in list
            .as_array()
            .ok_or_else(|| invalid("invalid port binding"))?
        {
            let host = parse_port(binding["HostPort"].as_str().unwrap_or_default())?;
            let host_ip = match binding["HostIp"].as_str().unwrap_or_default() {
                "" => Ipv4Addr::UNSPECIFIED,
                value => value
                    .parse::<Ipv4Addr>()
                    .map_err(|_| unsupported("only IPv4 host addresses are supported"))?,
            };
            ports.push(Port {
                host_ip,
                host,
                container,
                protocol,
            });
        }
    }
    Ok(ports)
}

fn parse_port(port: &str) -> Result<u16, Failure> {
    port.parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .ok_or_else(|| invalid("expected a port between 1 and 65535"))
}

pub(super) fn settings(
    endpoint: Option<EndpointRecord>,
    port_bindings: &Value,
    running: bool,
) -> Value {
    let mut networks = Map::new();
    if let Some(endpoint) = endpoint {
        networks.insert(endpoint.network_name, json!({
            "NetworkID": endpoint.network_id,
            "Aliases": serde_json::from_str::<Value>(&endpoint.aliases_json).unwrap_or_default(),
            "IPAddress": if running { address(endpoint.address).to_string() } else { String::new() },
            "IPPrefixLen": if running { 24 } else { 0 },
            "Gateway": if running { GATEWAY.to_string() } else { String::new() },
        }));
    }
    json!({
        "Networks": networks,
        "Ports": if running { port_bindings.as_object().cloned().unwrap_or_default() } else { Map::new() },
    })
}

pub(super) fn public_ports(config: &Value, running: bool) -> Vec<Value> {
    if !running {
        return Vec::new();
    }
    ports(config)
        .unwrap_or_default()
        .iter()
        .map(|port| {
            json!({
                "IP": port.host_ip.to_string(),
                "PrivatePort": port.container,
                "PublicPort": port.host,
                "Type": port.protocol.as_str(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_describes_tcp_and_udp_port_bindings() {
        let config = json!({
            "HostConfig": {
                "PortBindings": {
                    "8080/tcp": [{"HostIp": "127.0.0.1", "HostPort": "18080"}],
                    "5353/udp": [{"HostIp": "", "HostPort": "15353"}],
                }
            }
        });
        let parsed = ports(&config).unwrap();
        assert_eq!(parsed.len(), 2);
        let listed = public_ports(&config, true);
        assert_eq!(
            listed,
            vec![
                json!({"IP": "0.0.0.0", "PrivatePort": 5353, "PublicPort": 15353, "Type": "udp"}),
                json!({"IP": "127.0.0.1", "PrivatePort": 8080, "PublicPort": 18080, "Type": "tcp"}),
            ]
        );
        assert!(public_ports(&config, false).is_empty());

        let invalid_proto =
            json!({"HostConfig": {"PortBindings": {"8080/sctp": [{"HostPort": "8080"}]}}});
        assert_eq!(
            ports(&invalid_proto).unwrap_err().0,
            StatusCode::NOT_IMPLEMENTED
        );
    }
}
