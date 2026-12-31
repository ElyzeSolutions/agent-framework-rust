//! A server finds a workflow that is a tool of an agent. All callers would share its state.
//!
//! The Python tests ask the search itself. In Rust an endpoint says what the search found when it is built.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{A2ui, A2uiAgent, AgUiAgent, AgUiWorkflow, EventSource};
use agent_framework_core::{Agent, AgentInfo, AgentStream, IntoTools, RunRequest, Tool};
use agent_framework_testkit::{FakeClient, Reply};

use crate::support::scopes::*;

/// An agent that gets its tools later, so two agents can have each other.
#[derive(Clone)]
pub struct Growing {
    info: AgentInfo,
    tools: Arc<Mutex<Vec<Tool>>>,
}

impl Growing {
    pub fn new(name: &str) -> Self {
        let info = agent_with(name, WORKFLOW_TOOL, Vec::<Tool>::new())
            .info()
            .clone();
        Self {
            info,
            tools: Arc::default(),
        }
    }

    /// `agent.default_options["tools"] = tools`
    pub fn gets(&self, tools: impl IntoTools) {
        *self.tools.lock().unwrap() = tools.into_tools();
    }
}

impl Agent for Growing {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn tools(&self) -> Vec<Tool> {
        self.tools.lock().unwrap().clone()
    }

    fn respond(&self, _: RunRequest) -> AgentStream {
        unreachable!("no test runs it")
    }
}

/// Is a workflow found? The error must have the name of its tool.
fn is_found(source: impl EventSource + 'static) -> bool {
    match try_app(source, Mode::SingleUser) {
        Ok(_) => false,
        Err(error) => {
            assert!(error.to_string().contains(WORKFLOW_TOOL), "{error}");
            true
        }
    }
}

fn is_found_in(agent: impl Agent + 'static) -> bool {
    is_found(AgUiAgent::new(agent))
}

#[test]
fn test_workflow_agent_tools_names_the_tool_in_every_form() {
    for (form, endpoint) in forms() {
        let error = endpoint.expect_err(form).to_string();
        assert!(error.contains(&format!("'{WORKFLOW_TOOL}'")), "{form}");
    }
}

#[test]
fn test_workflow_agent_tools_ignores_the_tools_of_ordinary_agents() {
    let inner = tool_of(Recorded::new().agent(), "sub_agent_tool");
    assert!(!is_found_in(agent_with("outer", WORKFLOW_TOOL, inner)));
}

#[test]
fn test_workflow_agent_tools_finds_nothing_in_a_workflow_without_tools() {
    assert!(!is_found(AgUiWorkflow::new(Recorded::new().workflow())));
}

/// Two agents that have each other as a tool, and the second one has these tools too.
fn circle(more: impl IntoTools) -> Growing {
    let (first, second) = (Growing::new("first"), Growing::new("second"));
    second.gets((tool_of(first.clone(), "first_tool"), more));
    first.gets(tool_of(second, "second_tool"));
    first
}

#[test]
fn test_workflow_agent_tools_terminates_when_agents_delegate_to_each_other() {
    let first = circle(None::<Tool>);
    assert!(!is_found_in(first.clone()));
    first.gets(None::<Tool>);
}

#[test]
fn test_workflow_agent_tools_reports_a_workflow_tool_that_sits_behind_a_cycle() {
    let first = circle(Recorded::new().workflow_tool());
    assert!(is_found_in(first.clone()));
    first.gets(None::<Tool>);
}

#[test]
fn test_workflow_agent_tools_looks_through_a2ui_runners() {
    let outer = agent_with("outer", WORKFLOW_TOOL, Recorded::new().workflow_tool());
    let designer = FakeClient::new(Vec::<Reply>::new());
    let settings = A2ui::new(Arc::new(designer));
    assert!(is_found_in(A2uiAgent::new(Arc::new(outer), settings)));
}
