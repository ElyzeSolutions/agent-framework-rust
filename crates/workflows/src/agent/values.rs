//! Values of the program for the agents of a run.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::Agent;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::info;

use crate::WorkflowGraph;

/// The place of the values in the shared state. So they are in each checkpoint.
pub(crate) const RUN_VALUES: &str = "_workflow_run_kwargs";

/// JSON values of the program for the agents of a run, see [`WorkflowRun::values`](crate::WorkflowRun::values).
///
/// The tools and the middleware of an agent find them in their values. The model never sees them. They are in the checkpoints of the
/// workflow, so do not put a secret into them: use [`WorkflowRun::value`](crate::WorkflowRun::value) for it.
///
/// ```
/// use agent_framework_workflows::RunValues;
///
/// let values = RunValues::new().with("tenant", "north").with_for("writer", "language", "de");
/// assert_eq!(values.get_for("writer")["tenant"], "north");
/// assert_eq!(values.get_for("reviewer").len(), 1);
/// ```
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunValues {
    shared: JsonMap,
    executors: BTreeMap<String, JsonMap>,
    /// Values for executors that this workflow does not have. They are for the workflows inside of it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    elsewhere: BTreeMap<String, JsonMap>,
}

impl RunValues {
    /// No values.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a value for all agents.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.shared.insert(name.into(), value.into());
        self
    }

    /// Adds a value for one agent. It goes before a value for all with the same name.
    ///
    /// `executor` is the id of the executor. The name of its agent works too when only one executor has it.
    #[must_use]
    pub fn with_for(
        mut self,
        executor: impl Into<String>,
        name: impl Into<String>,
        value: impl Into<Value>,
    ) -> Self {
        let own = self.executors.entry(executor.into()).or_default();
        own.insert(name.into(), value.into());
        self
    }

    /// The values for an executor.
    #[must_use]
    pub fn get_for(&self, executor_id: &str) -> JsonMap {
        let mut values = self.shared.clone();
        if let Some(own) = self.executors.get(executor_id) {
            values.extend(own.clone());
        }
        values
    }

    /// True without any value.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shared.is_empty() && self.executors.is_empty() && self.elsewhere.is_empty()
    }

    /// Replaces the names of agents with the ids of their executors.
    pub(crate) fn resolve(self, graph: &WorkflowGraph) -> Result<Self> {
        let names = AgentNames::new(graph);
        let ambiguous = |name: &&String| {
            let ids = names.0.get(name.as_str());
            graph.executor(name).is_none() && ids.is_some_and(|ids| ids.len() > 1)
        };
        let ambiguous: Vec<&String> = self.executors.keys().filter(ambiguous).collect();
        if !ambiguous.is_empty() {
            let text = format!(
                "Ambiguous agent name(s) in the values of the run: {}. Use the ids of the executors.",
                crate::graph::list(ambiguous)
            );
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let (mut executors, mut elsewhere) = (BTreeMap::new(), self.elsewhere);
        for (name, values) in self.executors {
            let id = match names.0.get(name.as_str()).and_then(BTreeSet::first) {
                Some(id) if graph.executor(&name).is_none() => (*id).to_owned(),
                _ if graph.executor(&name).is_some() => name,
                _ => {
                    elsewhere.insert(name, values);
                    continue;
                }
            };
            if executors.insert(id.clone(), values).is_some() {
                let text = format!(
                    "The values of the run name the executor '{id}' two times: with its id and with the name of its agent."
                );
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
        }
        if executors.is_empty() && elsewhere.is_empty() {
            info!("The values of the run are global kwargs for all executors.");
        } else {
            // Safe in a log: `list` gives the names of executors.
            info!(
                "The values of the run have per-executor kwargs for: {}",
                crate::graph::list(executors.keys().chain(elsewhere.keys()))
            );
        }
        Ok(Self {
            shared: self.shared,
            executors,
            elsewhere,
        })
    }

    /// The values for the workflow inside of the executor `own_id`. A value for an executor of the outer workflow is not for an
    /// executor with the same id inside. Only the id of the executor itself can mean both.
    pub(crate) fn inside(mut self, own_id: &str, inner: &WorkflowGraph) -> Self {
        let mut executors = self.elsewhere;
        let names = AgentNames::new(inner);
        let is_agent = || names.0.get(own_id).is_some_and(|ids| ids.len() == 1);
        if (inner.executor(own_id).is_some() || is_agent())
            && let Some(own) = self.executors.remove(own_id)
        {
            executors.insert(own_id.to_owned(), own);
        }
        Self {
            shared: self.shared,
            executors,
            elsewhere: BTreeMap::new(),
        }
    }
}

/// Shows no values: they can be private.
impl std::fmt::Debug for RunValues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunValues")
            .field("shared", &self.shared.keys().collect::<Vec<_>>())
            .field("executors", &self.executors.keys().collect::<Vec<_>>())
            .field("elsewhere", &self.elsewhere.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// The names of the agents, and the executors that have them.
struct AgentNames<'a>(BTreeMap<&'a str, BTreeSet<&'a str>>);

impl<'a> AgentNames<'a> {
    fn new(graph: &'a WorkflowGraph) -> Self {
        let mut names: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for executor in graph.executors() {
            let agent = executor.agent().map(Agent::info);
            if let Some(name) = agent.and_then(|info| info.name.as_deref()) {
                names.entry(name).or_default().insert(executor.id());
            }
        }
        Self(names)
    }
}
