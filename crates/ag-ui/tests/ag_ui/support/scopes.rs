//! `workflow_scope_helpers`: agents and workflows that remember who used them, and the endpoints for two people.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, AgUiWorkflow, Endpoint, EndpointBuilder, EventSource, MemorySnapshots,
    Refusal, RequestFacts,
};
use agent_framework_agent::{ChatAgent, ChatAgentBuilder, SessionHistory};
use agent_framework_core::types::{Result, Role};
use agent_framework_core::{Agent, ChatRequest, History, IntoTools, Session, Tool};
use agent_framework_testkit::{FakeClient, Reply, tool};
use agent_framework_workflows::{
    AgentExecutor, Executor, SubWorkflow, Workflow, WorkflowAgent, WorkflowBuilder,
};
use http::StatusCode;
use serde_json::{Value, json};

use super::endpoint::{Answered, request, send_raw};
use super::provider::Provider;
use super::run::{calls, says};
use super::stream::no_error;
use super::talk::{Ran, codes};
use super::types;
use super::values::joined;
use super::workflow::texts;

pub const REPLY: &str = "model-reply";
pub const OUTER_REPLY: &str = "outer-reply";
pub const WORKFLOW_TOOL: &str = "worker_tool";
const INVOKE: &str = "invoke:";

/// How the endpoint knows the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// From a header.
    Authorization,
    /// From the request. No real program can do that.
    Snapshot,
    SingleUser,
}

pub const SCOPES: [Mode; 2] = [Mode::Authorization, Mode::Snapshot];
pub const MODES: [Mode; 3] = [Mode::Authorization, Mode::Snapshot, Mode::SingleUser];

/// `RecordingChatClient`: a model that remembers what it read, and in which session.
#[derive(Clone)]
pub struct Recorded {
    pub client: FakeClient,
    /// The values with which the tool ran.
    pub executed: Ran,
    sessions: Arc<Mutex<Vec<String>>>,
}

impl Recorded {
    pub fn new() -> Self {
        Self {
            client: FakeClient::new((0..8).map(|_| Reply::decide(respond))),
            executed: Ran::new(),
            sessions: Arc::default(),
        }
    }

    /// `build_agent(client)`: the history is in the session.
    pub fn agent(&self) -> ChatAgent {
        self.builder().build().expect("an agent")
    }

    pub fn builder(&self) -> ChatAgentBuilder {
        let sessions = Arc::clone(&self.sessions);
        let watch = Provider::new("watch").before(move |turn| {
            let mut sessions = sessions.lock().unwrap();
            sessions.push(turn.session.id().to_owned());
        });
        let executed = self.executed.clone();
        let gated = tool("gated_action", &["value"], move |values| {
            let value = values["value"].as_str().unwrap_or_default();
            executed.log(value);
            format!("completed:{value}")
        });
        let agent = ChatAgent::builder(self.client.clone()).name("worker");
        let agent = agent.tools(gated.needs_approval());
        let agent = agent.provider(History::new(SessionHistory::with_id("history")));
        agent.provider(watch)
    }

    /// `build_workflow(build_agent(client))`
    pub fn workflow(&self) -> Workflow {
        workflow_of(self.agent())
    }

    /// The same as an agent.
    pub fn workflow_agent(&self) -> WorkflowAgent {
        as_agent(&self.workflow())
    }

    /// `build_workflow_tool(client)`
    pub fn workflow_tool(&self) -> Tool {
        tool_of(self.workflow_agent(), WORKFLOW_TOOL)
    }

    pub fn calls(&self) -> usize {
        self.client.calls()
    }

    /// Did the model read this text in the call with this number?
    pub fn saw(&self, text: &str, call: usize) -> bool {
        let requests = self.client.requests();
        let mut messages = requests[call].messages.visible();
        messages.any(|message| message.text().contains(text))
    }

    pub fn ever_saw(&self, text: &str) -> bool {
        (0..self.calls()).any(|call| self.saw(text, call))
    }

    /// The ids of the sessions, one for each run.
    pub fn sessions(&self) -> Vec<String> {
        self.sessions.lock().unwrap().clone()
    }
}

fn last_text(request: &ChatRequest) -> (Role, String) {
    let last = request.messages.visible().last().expect("a message");
    (last.role.clone(), last.text())
}

fn respond(request: &ChatRequest) -> Reply {
    let (role, text) = last_text(request);
    match text.strip_prefix(INVOKE) {
        Some(value) if role == Role::USER => {
            calls("gated_action", "gated-call", json!({"value": value}))
        }
        _ => says(REPLY),
    }
}

/// A workflow with this agent. The executor makes its own session.
pub fn workflow_of(agent: impl Agent + 'static) -> Workflow {
    built(AgentExecutor::new(Arc::new(agent)))
}

/// `build_workflow(agent, session=session)`
pub fn workflow_in(agent: impl Agent + 'static, session: &Session) -> Workflow {
    built(AgentExecutor::new(Arc::new(agent)).session(session))
}

fn built(executor: AgentExecutor) -> Workflow {
    only(&executor.id("worker").build().expect("an executor"))
}

/// A workflow of this one executor, whose output is the one of the workflow.
pub fn only(executor: &Executor) -> Workflow {
    let builder = WorkflowBuilder::new(executor).output_from([executor]);
    builder.build().expect("a workflow")
}

/// A workflow of this one executor.
pub fn alone_in(executor: &Executor) -> Workflow {
    WorkflowBuilder::new(executor).build().expect("a workflow")
}

pub fn as_agent(workflow: &Workflow) -> WorkflowAgent {
    workflow.as_agent().name("worker_agent").build().unwrap()
}

/// `agent.as_tool(name=name)`
pub fn tool_of(agent: impl Agent + 'static, name: &str) -> Tool {
    let tool = agent_framework_agent::AgentTool::new(agent).name(name);
    tool.build().expect("a tool")
}

/// `build_agent_with_tools`: its model calls the tool with this name, and answers then.
pub fn agent_with(name: &str, tool_name: &'static str, tools: impl IntoTools) -> ChatAgent {
    let client = FakeClient::new((0..8).map(|_| {
        Reply::decide(move |request| {
            let (role, text) = last_text(request);
            if role == Role::TOOL {
                says(OUTER_REPLY)
            } else {
                calls(tool_name, "outer-call", json!({"task": text}))
            }
        })
    }));
    let agent = ChatAgent::builder(client).name(name).tools(tools);
    agent.build().expect("an agent")
}

/// `build_workflow_whose_agent_has_tools`
pub fn holder(tools: impl IntoTools) -> Workflow {
    workflow_of(agent_with("holder", WORKFLOW_TOOL, tools))
}

/// `build_runner_with_a_workflow_tool`: an endpoint for each form that has a workflow as a tool, with the name of the form.
pub fn forms() -> Vec<(&'static str, Result<Endpoint>)> {
    let tool = || Recorded::new().workflow_tool();
    let outer = || agent_with("outer", WORKFLOW_TOOL, tool());
    let inner = tool_of(outer(), "outer_tool");
    let coordinator = agent_with("coordinator", WORKFLOW_TOOL, inner);
    let nested = SubWorkflow::new("inner", &holder(tool())).build().unwrap();
    let behind = as_agent(&holder(tool()));
    let screen = |agent: ChatAgent| try_app(AgUiAgent::new(agent), Mode::SingleUser);
    let workflow = |it: Workflow| try_app(AgUiWorkflow::new(it), Mode::SingleUser);
    vec![
        ("agent", screen(outer())),
        ("sub_agent", screen(coordinator)),
        ("executor_agent", workflow(holder(tool()))),
        (
            "workflow_agent_runner",
            try_app(AgUiAgent::new(behind), Mode::SingleUser),
        ),
        ("nested_workflow", workflow(alone_in(&nested))),
    ]
}

/// An agent for a screen, with or without stored conversations.
pub fn shown(agent: impl Agent + 'static, is_stored: bool) -> AgUiAgent {
    let mut options = AgUiOptions::new();
    if is_stored {
        options = options.snapshots(MemorySnapshots::new());
    }
    AgUiAgent::with_options(agent, options)
}

/// The same for a workflow.
pub fn stored(workflow: AgUiWorkflow, is_stored: bool) -> AgUiWorkflow {
    if is_stored {
        workflow.snapshots(MemorySnapshots::new())
    } else {
        workflow
    }
}

/// `build_app(runner, scope_mode)`
pub fn app(source: impl EventSource + 'static, mode: Mode) -> Endpoint {
    try_app(source, mode).expect("an endpoint")
}

pub fn try_app(source: impl EventSource + 'static, mode: Mode) -> Result<Endpoint> {
    let endpoint = Endpoint::builder(source).keepalive(None);
    match mode {
        Mode::Authorization => by_header(endpoint),
        Mode::Snapshot => endpoint.scope(|caller| async move {
            let fields = caller.input.forwarded_props.clone().unwrap();
            let name = fields["principal"].as_str().unwrap();
            Ok(RequestFacts::scoped(format!("principal:{name}")))
        }),
        Mode::SingleUser => endpoint.single_user(),
    }
    .build()
}

fn by_header(endpoint: EndpointBuilder) -> EndpointBuilder {
    endpoint.scope(|caller| async move {
        let header = caller.parts.headers.get("authorization");
        let token = header.and_then(|value| value.to_str().ok()?.strip_prefix("token-"));
        match token {
            Some(name @ ("alice" | "bob")) => Ok(RequestFacts::scoped(format!("principal:{name}"))),
            _ => Err(Refusal::new(StatusCode::UNAUTHORIZED, "Who are you?")),
        }
    })
}

/// `post_run(http, principal, thread_id, text)`
pub async fn say_as(endpoint: &Endpoint, person: &str, thread: &str, text: &str) -> Value {
    let messages = json!([{"role": "user", "content": text}]);
    post_with(endpoint, person, thread, &json!({"messages": messages})).await
}

/// The same with these fields of the request.
pub async fn post_with(endpoint: &Endpoint, person: &str, thread: &str, fields: &Value) -> Value {
    let base = json!({"threadId": thread, "forwardedProps": {"principal": person}});
    let mut request = request(joined(&[base, fields.clone()]).to_string());
    let token = format!("token-{person}").parse().expect("a header");
    request.headers_mut().insert("authorization", token);
    let answered: Answered = send_raw(endpoint, request).await;
    answered.events()
}

/// The run came to the model, and ended without an error.
pub fn is_completed(events: &Value) {
    no_error(events);
    assert!(texts(events).contains(REPLY), "{events}");
    assert!(types(events).contains(&"RUN_FINISHED".to_owned()));
}

/// The run ended with this code before it began.
pub fn is_refused(events: &Value, code: &str) {
    assert_eq!(types(events), ["RUN_STARTED", "RUN_ERROR"]);
    assert_eq!(codes(events), json!([code]));
}

pub fn is_conflict(events: &Value) {
    is_refused(events, "WORKFLOW_SCOPE_CONFLICT");
}
