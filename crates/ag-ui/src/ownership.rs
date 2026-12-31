//! Agents that keep conversations themselves, and to whom these belong.
//!
//! A workflow keeps the conversations and the open questions of its agents itself, not in the session of a caller. So the
//! first scope that runs it is its owner, and every other scope is refused.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Agent, OwnState, OwnerMark, Tool};

/// Why a request cannot run: the text and the code for the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Refused {
    pub(crate) message: &'static str,
    pub(crate) code: &'static str,
}

const OTHER_SCOPE: Refused = Refused {
    message: "This workflow is bound to a different authorization scope.",
    code: "WORKFLOW_SCOPE_CONFLICT",
};
const WORKFLOW_TOOL: Refused = Refused {
    message: "This agent exposes a workflow as a tool, which AG-UI does not support.",
    code: "WORKFLOW_AGENT_TOOL_UNSUPPORTED",
};

/// Makes the scope the owner of what these parts keep, or says why not. Nothing changes after a refusal.
pub(crate) fn claim(name: &str, state: &dyn OwnState, scope: Option<&str>) -> Result<(), Refused> {
    let tools = tools_of_workflow(state);
    if !tools.is_empty() {
        // Safe in a log: `tool_error` has only names that the program chose.
        tracing::error!("{}", tool_error(name, &tools));
        return Err(WORKFLOW_TOOL);
    }
    claim_marks(name, &state.owners(), scope)
}

fn claim_marks(name: &str, marks: &[OwnerMark], scope: Option<&str>) -> Result<(), Refused> {
    if OwnerMark::claim(marks, scope) {
        return Ok(());
    }
    tracing::error!(
        workflow = name,
        "The workflow holds an agent executor or a session that already serves a different authorization scope, or runs \
         without a scope. Such a session keeps the conversation and the approvals of one scope. Give \
         `AgUiWorkflow::per_thread` a function that builds a new workflow with new executors and sessions for each call, \
         or open the endpoint with `single_user` when all callers are the same person."
    );
    Err(OTHER_SCOPE)
}

/// The same for an agent. Most agents keep all in the session of their caller, so only their tools count.
///
/// `mark` is for an agent that keeps something but has no marks of its own.
pub(crate) fn claim_agent(
    agent: &Arc<dyn Agent>,
    mark: &OwnerMark,
    scope: Option<&str>,
) -> Result<(), Refused> {
    let name = agent.info().name.as_deref().unwrap_or("agent");
    if let Some(state) = agent.own_state() {
        return claim(name, state, scope);
    }
    let tools = tools_of_agent(agent);
    if !tools.is_empty() {
        // Safe in a log: `tool_error` has only names that the program chose.
        tracing::error!("{}", tool_error(name, &tools));
        return Err(WORKFLOW_TOOL);
    }
    if agent.keeps_state() {
        return claim_marks(name, std::slice::from_ref(mark), scope);
    }
    Ok(())
}

/// Finds a workflow behind a tool when the program starts, not at the first request.
pub(crate) fn check_agent(agent: &Arc<dyn Agent>) -> Result<()> {
    let name = agent.info().name.as_deref().unwrap_or("agent");
    refuse_tools(name, &tools_of_agent(agent))
}

/// The same for a workflow.
#[cfg(feature = "workflows")]
pub(crate) fn check(name: &str, state: &dyn OwnState) -> Result<()> {
    refuse_tools(name, &tools_of_workflow(state))
}

fn refuse_tools(name: &str, tools: &[String]) -> Result<()> {
    if tools.is_empty() {
        return Ok(());
    }
    Err(Error::new(ErrorKind::InvalidValue, tool_error(name, tools)))
}

fn tool_error(name: &str, tools: &[String]) -> String {
    let tools: Vec<_> = tools.iter().map(|tool| format!("'{tool}'")).collect();
    format!(
        "AG-UI does not support an agent that exposes a workflow as a tool (`WorkflowAgent::as_tool()`), because every \
         caller of '{name}' would share the state of that workflow. Remove the tool: {}. Serve the workflow with \
         `AgUiWorkflow::per_thread`, or build the workflow inside of the tool for each call.",
        tools.join(", ")
    )
}

fn tools_of_agent(agent: &Arc<dyn Agent>) -> Vec<String> {
    let mut search = Search::default();
    search.agent(agent);
    search.found
}

fn tools_of_workflow(state: &dyn OwnState) -> Vec<String> {
    let mut search = Search::default();
    for agent in state.agents() {
        search.agent(&agent);
    }
    search.found
}

/// True when the agent keeps something itself. What only its tools keep does not count: the search looks at each of them.
fn remembers(agent: &Arc<dyn Agent>) -> bool {
    let all = agent.state_ids();
    if agent.own_state().is_some() || all.is_empty() {
        return agent.keeps_state();
    }
    let tools: Vec<_> = agent.tools().iter().flat_map(Tool::state_ids).collect();
    all.iter().any(|id| !tools.contains(id))
}

/// Looks for tools that are a workflow. It sees the tools that an agent has at any time, not those that a provider adds
/// during a run, and not a workflow that the code of a tool calls.
#[derive(Default)]
struct Search {
    found: Vec<String>,
    names: BTreeSet<String>,
    /// Two agents can have each other as a tool.
    seen: HashSet<*const ()>,
}

impl Search {
    fn agent(&mut self, first: &Arc<dyn Agent>) {
        let mut open = vec![Arc::clone(first)];
        while let Some(agent) = open.pop() {
            if !self.seen.insert(Arc::as_ptr(&agent).cast()) {
                continue;
            }
            let mut next = agent.own_state().map_or_else(Vec::new, OwnState::agents);
            for tool in agent.tools() {
                let Some(inner) = tool.agent() else {
                    continue;
                };
                if !remembers(inner) {
                    next.push(Arc::clone(inner));
                } else if self.names.insert(tool.name().to_owned()) {
                    self.found.push(tool.name().to_owned());
                }
            }
            // The last one comes out first, so the search keeps the order of the program.
            open.extend(next.into_iter().rev());
        }
    }
}
