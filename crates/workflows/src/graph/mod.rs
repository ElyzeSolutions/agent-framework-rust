//! The graph of a workflow, as data.

mod build;
mod designation;
mod edge;
mod node;
mod problem;
mod route;
mod signature;
mod validate;

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::Arc;

use agent_framework_core::types::Result;

pub(crate) use build::Settings;
pub use build::{HistoryKeeper, Switch, WorkflowBuilder};
pub use designation::{Designation, Yielded};
pub use edge::{Edge, EdgeGroup, EdgeGroupKind, SwitchCase};
pub use node::Node;
pub use problem::GraphProblem;
pub use route::{Condition, Selection};
pub(crate) use signature::{canonical, sha256};

use crate::Executor;

/// Executors and the edges between them. All clones are the same graph.
#[derive(Debug, Clone)]
pub struct WorkflowGraph(Arc<Parts>);

#[derive(Debug)]
struct Parts {
    start_id: String,
    executors: Vec<Executor>,
    places: HashMap<Arc<str>, usize>,
    groups: Vec<EdgeGroup>,
}

impl WorkflowGraph {
    /// Puts a graph together. [`WorkflowGraph::validate`] finds mistakes in it.
    ///
    /// # Errors
    ///
    /// Two different executors have the same id.
    pub fn new(
        start_id: impl Into<String>,
        executors: Vec<Executor>,
        groups: Vec<EdgeGroup>,
    ) -> Result<Self> {
        let mut places = HashMap::with_capacity(executors.len());
        for (place, executor) in executors.iter().enumerate() {
            if places.insert(executor.shared_id(), place).is_some() {
                let executor_id = executor.id().to_owned();
                return Err(GraphProblem::ExecutorDuplication { executor_id }.into_error());
            }
        }
        Ok(Self(Arc::new(Parts {
            start_id: start_id.into(),
            executors,
            places,
            groups,
        })))
    }

    /// The executor that gets the input.
    #[must_use]
    pub fn start_id(&self) -> &str {
        &self.0.start_id
    }

    /// All executors, in the order in which the author added them.
    #[must_use]
    pub fn executors(&self) -> &[Executor] {
        &self.0.executors
    }

    /// The executor with this id.
    #[must_use]
    pub fn executor(&self, id: &str) -> Option<&Executor> {
        self.0.executors.get(*self.0.places.get(id)?)
    }

    /// All groups of edges, also the internal ones.
    #[must_use]
    pub fn groups(&self) -> &[EdgeGroup] {
        &self.0.groups
    }
}

/// Writes a list for a message: `['a', 'b']`.
pub(crate) fn list<T: Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> = items.into_iter().map(|item| format!("'{item}'")).collect();
    format!("[{}]", items.join(", "))
}
