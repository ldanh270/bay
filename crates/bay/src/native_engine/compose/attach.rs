use std::collections::BTreeMap;

use tokio::{
    signal::unix::{SignalKind, signal},
    task::JoinSet,
};

use super::{Client, Up, change, timeout_query, write_logs};
use crate::native_engine::commands::wait_for_exit;

pub(super) async fn run(
    engine: &Client,
    containers: BTreeMap<&str, String>,
    options: &Up,
) -> Result<u8, String> {
    let mut interrupts = signal(SignalKind::interrupt()).map_err(|error| error.to_string())?;
    let mut termination = signal(SignalKind::terminate()).map_err(|error| error.to_string())?;
    let mut watchers = JoinSet::new();
    for (service, id) in &containers {
        let engine = engine.clone();
        let service = (*service).to_owned();
        let id = id.clone();
        watchers.spawn(async move {
            write_logs(&engine, &id, true).await?;
            Ok::<_, String>((service, wait_for_exit(&engine, &id).await?))
        });
    }

    let mut stopping = false;
    let mut interrupted = false;
    let mut code = 0;
    while !watchers.is_empty() {
        let exit = tokio::select! {
            exit = watchers.join_next() => exit,
            _ = interrupts.recv() => None,
            _ = termination.recv() => None,
        };
        let Some(result) = exit else {
            if stopping {
                break;
            }
            interrupted = true;
            stopping = true;
            stop(engine, &containers, options.timeout.as_deref()).await?;
            continue;
        };
        let outcome = result
            .map_err(|error| error.to_string())
            .and_then(|result| result);
        let (service, status) = match outcome {
            Ok(exit) => exit,
            Err(error) => {
                return match stop(engine, &containers, options.timeout.as_deref()).await {
                    Ok(()) => Err(error),
                    Err(stop) => Err(format!("{error}; stopping services failed: {stop}")),
                };
            }
        };
        if options
            .exit_code_from
            .as_ref()
            .is_some_and(|target| target == &service)
            || (options.exit_code_from.is_none() && !stopping && code == 0)
        {
            code = status;
        }
        if options.abort_on_exit && !stopping && !watchers.is_empty() {
            stopping = true;
            stop(engine, &containers, options.timeout.as_deref()).await?;
        }
    }
    Ok(if interrupted { 0 } else { code })
}

async fn stop(
    engine: &Client,
    containers: &BTreeMap<&str, String>,
    timeout: Option<&str>,
) -> Result<(), String> {
    let mut stoppers = JoinSet::new();
    for id in containers.values() {
        let engine = engine.clone();
        let id = id.clone();
        let timeout = timeout.map(str::to_owned);
        stoppers.spawn(async move {
            change(&engine, &id, "stop", &timeout_query(timeout.as_deref())).await
        });
    }
    let mut failure = None;
    while let Some(result) = stoppers.join_next().await {
        if let Err(error) = result
            .map_err(|error| error.to_string())
            .and_then(|result| result)
        {
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}
