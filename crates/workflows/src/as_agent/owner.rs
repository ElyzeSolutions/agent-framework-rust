//! To whom the conversations in a workflow belong.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{Agent, BoxFuture, OwnState, Owner, RunRequest};
use tracing::warn;

use super::run::take_run_values;
use crate::{FunctionWorkflow, Workflow};

/// An agent that hears a no can ask again, and nobody sees these questions. After so many times they stay open.
const MOST_ROUNDS: usize = 3;

/// The agent executors keep conversations. A workflow without one belongs to nobody.
impl OwnState for Workflow {
    fn owners(&self) -> Vec<Owner> {
        let mut owners = Vec::new();
        for executor in self.graph().executors() {
            owners.extend(executor.owners());
            if let Some(inner) = executor.workflow() {
                owners.extend(inner.owners());
            }
            if let Some(inner) = executor.agent().and_then(|agent| agent.own_state()) {
                owners.extend(inner.owners());
            }
        }
        owners
    }

    fn agents(&self) -> Vec<Arc<dyn Agent>> {
        let mut agents = Vec::new();
        for executor in self.graph().executors() {
            agents.extend(executor.agent().map(Arc::clone));
            if let Some(inner) = executor.workflow() {
                agents.extend(inner.agents());
            }
        }
        agents
    }

    fn cancel(
        &self,
        request_ids: BTreeSet<String>,
        mut run: RunRequest,
    ) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let run_values = take_run_values(&mut run.values);
            let (mut gone, kept): (Vec<_>, Vec<_>) =
                open_ids(self).partition(|id| request_ids.contains(id));
            for _ in 0..MOST_ROUNDS {
                if gone.is_empty() {
                    return Ok(());
                }
                let mut work = self
                    .resume()
                    .cancel(gone)
                    .tools(run.options.tools.iter().cloned())
                    .typed_values(run.values.clone())
                    .stop(&run.stop);
                if let Some(values) = &run_values {
                    work = work.values(values.clone());
                }
                work.await?;
                gone = open_ids(self).filter(|id| !kept.contains(id)).collect();
            }
            if !gone.is_empty() {
                warn!(
                    workflow = self.name(),
                    "The workflow asks again after each cancelled question."
                );
            }
            Ok(())
        })
    }
}

fn open_ids(workflow: &Workflow) -> impl Iterator<Item = String> {
    let open = workflow.open_requests().into_iter();
    open.map(|request| request.request_id)
}

/// Nobody can see which agents a function uses, and it gets the sessions for them from its author. Its
/// open questions stop nobody: a new message starts it again.
impl OwnState for FunctionWorkflow {
    fn owners(&self) -> Vec<Owner> {
        Vec::new()
    }

    fn agents(&self) -> Vec<Arc<dyn Agent>> {
        Vec::new()
    }
}
