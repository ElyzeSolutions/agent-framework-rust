//! Who plans the work of a Magentic team.

use std::sync::Arc;

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{Agent, BoxFuture};
use agent_framework_workflows::{BoxError, Context};
use serde_json::Value;

use super::ledger::MagenticProgressLedger;
use super::types::MagenticContext;

/// Plans the work of a team and looks at its progress.
///
/// The workflow calls one manager for one message at a time. A manager that remembers something gives it to the checkpoints with
/// [`MagenticManager::save`]. [`StandardMagenticManager`](crate::StandardMagenticManager) is the usual one.
pub trait MagenticManager: Send + Sync {
    /// Makes the first plan. The message has everything that the manager wants to see again later, for example facts and steps.
    fn plan<'a>(
        &'a self,
        task: MagenticContext,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<Message, BoxError>>;

    /// Makes a better plan, after a reset or with the messages of a person at the end of the history.
    fn replan<'a>(
        &'a self,
        task: MagenticContext,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<Message, BoxError>>;

    /// Looks at the progress and says who speaks next. After an error, the team begins again with a new plan.
    fn create_progress_ledger<'a>(
        &'a self,
        task: MagenticContext,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<MagenticProgressLedger, BoxError>>;

    /// Writes the output of the workflow.
    fn prepare_final_answer<'a>(
        &'a self,
        task: MagenticContext,
        ctx: &'a Context,
    ) -> BoxFuture<'a, Result<Message, BoxError>>;

    /// The agents that the manager asks. A server needs them to see whether two people would share something, see
    /// [`ExecutorBuilder::holds_agents`](agent_framework_workflows::ExecutorBuilder::holds_agents).
    fn agents(&self) -> Vec<Arc<dyn Agent>> {
        Vec::new()
    }

    /// The state for a checkpoint.
    ///
    /// # Errors
    ///
    /// The state has no JSON form.
    fn save(&self) -> Result<Value> {
        Ok(Value::Null)
    }

    /// Takes the state of a checkpoint back.
    ///
    /// # Errors
    ///
    /// The state has another form.
    fn restore(&self, state: Value) -> Result<()> {
        let _ = state;
        Ok(())
    }
}
