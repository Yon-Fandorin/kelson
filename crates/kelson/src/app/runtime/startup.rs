use kelson_config::Config;
use tokio::task;

use super::super::error::RunError;
use crate::{
    ShutdownHandle,
    settings::{LogLayers, Registry, State},
    telemetry,
};

// The builder hands these inputs to the supervisor at startup.
pub struct Inputs {
    pub config: Config,
    pub registry: Registry,
    pub layers: LogLayers,
}

pub async fn install(
    inputs: Inputs,
    stop: &ShutdownHandle,
) -> Result<Option<(State, telemetry::Handle)>, RunError> {
    let Inputs {
        config,
        registry,
        layers,
    } = inputs;

    if stop.requested_at().is_some() {
        return Ok(None);
    }

    let prepared = task::spawn_blocking(move || registry.prepare(config))
        .await
        .map_err(RunError::Join)??;
    if stop.requested_at().is_some() {
        return Ok(None);
    }

    let installed = task::spawn_blocking(move || prepared.install(layers))
        .await
        .map_err(RunError::Join)??;

    Ok(Some(installed))
}
