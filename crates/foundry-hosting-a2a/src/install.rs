//! What both hosts do when a server takes them.

use std::sync::Arc;

use agent_framework_a2a::protocol::AgentCard;
use agent_framework_a2a::server::{InMemoryTaskStore, TaskStore};
use agent_framework_core::telemetry::{Telemetry, features, mark_feature_used};
use agent_framework_core::types::{Error, Result};
use agent_framework_foundry_hosting::{FoundryServer, HostConfig, OpenTurns, StateStores};

use crate::card::{check, wrong};
use crate::handler::Handler;
use crate::routes;
use crate::runs::Runs;
use crate::shared::{Job, Shared};
use crate::tasks::Tasks;

/// How many ended tasks stay in memory on your own machine.
const KEPT_TASKS: usize = 1000;

/// The parts of a host that do not depend on who does the work.
pub(crate) struct Parts {
    pub(crate) card: AgentCard,
    pub(crate) state: Option<Arc<dyn StateStores>>,
    pub(crate) tasks: Option<Arc<dyn TaskStore>>,
    pub(crate) telemetry: Telemetry,
}

impl Parts {
    pub(crate) fn install(self, server: FoundryServer, job: Job) -> Result<FoundryServer> {
        let (input_modes, output_modes) = check(&self.card)?;
        let config = server.config().clone();
        let tasks = match self.tasks {
            Some(store) => Tasks::Program(store),
            None => tasks(self.state.as_ref(), &config.now())?,
        };
        let shared = Arc::new(Shared {
            config,
            job,
            tasks,
            input_modes,
            output_modes,
            telemetry: self.telemetry,
            runs: Arc::new(Runs::default()),
            open: OpenTurns::default(),
        });
        mark_feature_used(features::FOUNDRY_HOSTING_A2A);
        let handler = Handler::new(Arc::clone(&shared), self.card.clone());
        let server = server.with_routes(routes::routes(handler, &self.card));
        Ok(server.on_drain(move || drain(shared)))
    }
}

fn tasks(state: Option<&Arc<dyn StateStores>>, config: &HostConfig) -> Result<Tasks> {
    if !config.is_hosted {
        return Ok(state.map_or_else(
            || {
                let store = InMemoryTaskStore::new().with_terminal_task_limit(KEPT_TASKS);
                Tasks::Program(Arc::new(store))
            },
            |state| Tasks::State(Arc::clone(state), "a2a/tasks/local".to_owned()),
        ));
    }
    let names = [&config.agent_guid, &config.agent_name];
    let identity = names.into_iter().find(|name| !name.is_empty());
    let identity = identity
        .ok_or_else(|| wrong("Hosted default task storage requires a Foundry agent identity."))?;
    let state = state.ok_or_else(no_state)?;
    Ok(Tasks::State(
        Arc::clone(state),
        format!("a2a/tasks/{identity}"),
    ))
}

pub(crate) fn no_state() -> Error {
    wrong(
        "A host in the service needs the state store of the project. Give it with its method `state`.",
    )
}

/// Lets the tasks finish for the most part of the time that the server has. The others stop then, and save that they failed.
async fn drain(shared: Arc<Shared>) -> Result<()> {
    let time = shared.config.now().shutdown_timeout;
    let ended = shared.open.finish(time.mul_f32(0.8));
    if tokio::time::timeout(time, ended).await.is_err() {
        tracing::warn!("some tasks are not in their store, because the store was too slow");
    }
    Ok(())
}
