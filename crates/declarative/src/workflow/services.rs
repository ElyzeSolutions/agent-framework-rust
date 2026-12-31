//! What the actions of a workflow can reach by name.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::{Agent, Tool};

use crate::formula::FormulaLimits;
use crate::http::HttpRequestHandler;
use crate::mcp::McpToolHandler;

/// The agents and tools that the program gave, and the agents of the definition. An action reaches nothing else.
#[derive(Clone, Default)]
pub(crate) struct Services {
    pub(crate) agents: Arc<BTreeMap<String, Arc<dyn Agent>>>,
    pub(crate) tools: Arc<BTreeMap<String, Tool>>,
    pub(crate) http: Option<Arc<dyn HttpRequestHandler>>,
    pub(crate) mcp: Option<Arc<dyn McpToolHandler>>,
    /// How large the formulas of the actions may be.
    pub(crate) formulas: FormulaLimits,
}
