//! What the actions of a workflow can reach by name.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::{Agent, Tool};

/// The agents and tools that the program gave, and the agents of the definition. An action reaches nothing else.
#[derive(Clone, Default)]
pub(crate) struct Services {
    pub(crate) agents: Arc<BTreeMap<String, Arc<dyn Agent>>>,
    #[expect(dead_code, reason = "the action for tools comes next")]
    pub(crate) tools: Arc<BTreeMap<String, Tool>>,
}
