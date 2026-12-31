//! Where the tasks of all owners live.

use std::sync::Arc;

use agent_framework_a2a::IsolatedTaskStore;
use agent_framework_a2a::protocol::{A2AError, Task};
use agent_framework_a2a::server::TaskStore;
use agent_framework_foundry_hosting::StateStores;

use crate::runs::Runs;
use crate::state::StateTasks;

#[derive(Clone)]
pub(crate) enum Tasks {
    /// The state store of the service, and the start of the names in it.
    State(Arc<dyn StateStores>, String),
    /// A store of the program.
    Program(Arc<dyn TaskStore>),
}

impl Tasks {
    /// The tasks of one owner.
    pub(crate) fn of(&self, owner: &str, runs: &Arc<Runs>) -> Arc<dyn TaskStore> {
        match self {
            Self::State(stores, name) => Arc::new(StateTasks::new(stores, name, owner, runs)),
            Self::Program(store) => Arc::new(IsolatedTaskStore::new(Arc::clone(store), owner)),
        }
    }

    /// Reads a task, and its mark when the store has marks.
    pub(crate) async fn load(
        &self,
        owner: &str,
        runs: &Arc<Runs>,
        task_id: &str,
    ) -> Result<Option<(Task, Option<String>)>, A2AError> {
        match self {
            Self::State(stores, name) => {
                let tasks = StateTasks::new(stores, name, owner, runs);
                Ok(tasks
                    .load(task_id)
                    .await?
                    .map(|(task, mark)| (task, Some(mark))))
            }
            Self::Program(_) => {
                let found = self.of(owner, runs).get(task_id).await?;
                Ok(found.map(|task| (task, None)))
            }
        }
    }
}
