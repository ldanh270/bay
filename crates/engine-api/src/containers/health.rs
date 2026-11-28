use std::{io, path::Path, process::Stdio, time::Duration};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::Runtime;
use rdocker_state::Store;

const HEALTH_FILE: &str = "health.json";

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Healthcheck {
    #[serde(default)]
    test: Vec<String>,
    #[serde(default)]
    interval: u64,
    #[serde(default)]
    timeout: u64,
    #[serde(default)]
    start_period: u64,
    #[serde(default)]
    start_interval: u64,
    #[serde(default)]
    retries: u32,
}

pub(super) fn parse(value: &Value) -> Result<Option<Healthcheck>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let config: Healthcheck = serde_json::from_value(value.clone())
        .map_err(|error| format!("invalid healthcheck: {error}"))?;
    match config.test.as_slice() {
        [] => Ok(None),
        [kind] if kind == "NONE" => Ok(None),
        [kind, command] if kind == "CMD-SHELL" && !command.is_empty() => Ok(Some(config)),
        [kind, command, ..] if kind == "CMD" && !command.is_empty() => Ok(Some(config)),
        _ => Err("healthcheck requires CMD, CMD-SHELL, or NONE".into()),
    }
}

pub(super) fn read(bundle: &Path, config: &Value) -> Value {
    if parse(&config["Healthcheck"]).ok().flatten().is_none() {
        return Value::Null;
    }
    std::fs::read(bundle.join(HEALTH_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| status("starting", 0))
}

pub(super) fn reset(bundle: &Path, enabled: bool) -> io::Result<()> {
    if enabled {
        save(bundle, &status("starting", 0))
    } else {
        Ok(())
    }
}

impl Healthcheck {
    pub(super) async fn watch(&self, runtime: &Runtime, store: &Store, id: &str) -> io::Result<()> {
        let bundle = runtime.bundle(id);
        let content = tokio::fs::read(bundle.join("config.json")).await?;
        let value: Value = serde_json::from_slice(&content)?;
        let mut process = value["process"].clone();
        process["args"] = if self.test[0] == "CMD-SHELL" {
            json!(["/bin/sh", "-c", self.test[1]])
        } else {
            json!(self.test[1..])
        };
        let mut file = tempfile::NamedTempFile::new_in(&bundle)?;
        serde_json::to_writer(&mut file, &process)?;
        let started = Instant::now();
        let mut failures = 0_u32;
        let mut ready = false;
        let mut health = "starting";
        let threshold = if self.retries == 0 { 3 } else { self.retries };
        loop {
            let grace = Duration::from_nanos(self.start_period);
            let regular = interval(self.interval, 30);
            let inside_grace = !ready && started.elapsed() < grace;
            let delay = if inside_grace {
                interval(self.start_interval, 5).min(grace - started.elapsed().min(grace))
            } else {
                regular
            };
            tokio::time::sleep(delay).await;
            let result = async {
                let mut command = runtime.exec_command(store, id).await?;
                let result = command
                    .arg("exec")
                    .arg("--process")
                    .arg(file.path())
                    .arg(id)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .status()
                    .await?;
                Ok::<_, io::Error>(result.success())
            };
            let passed = matches!(
                tokio::time::timeout(interval(self.timeout, 30), result).await,
                Ok(Ok(true))
            );
            if passed {
                ready = true;
                failures = 0;
                health = "healthy";
            } else if ready || started.elapsed() >= grace {
                failures = failures.saturating_add(1);
                if failures >= threshold {
                    health = "unhealthy";
                }
            }
            save(&bundle, &status(health, failures))?;
        }
    }
}

fn interval(value: u64, default_secs: u64) -> Duration {
    if value == 0 {
        Duration::from_secs(default_secs)
    } else {
        Duration::from_nanos(value).max(Duration::from_millis(1))
    }
}

fn status(state: &str, failures: u32) -> Value {
    json!({"Status": state, "FailingStreak": failures, "Log": []})
}

fn save(bundle: &Path, value: &Value) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(bundle)?;
    serde_json::to_writer(&mut file, value)?;
    file.persist(bundle.join(HEALTH_FILE))?;
    Ok(())
}
