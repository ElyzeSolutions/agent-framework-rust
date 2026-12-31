//! A conversation with an endpoint in which a person answers questions.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiOptions, Endpoint, EventSource, MemorySnapshots};
use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest, Tool, ToolError};
use agent_framework_testkit::{FakeClient, tool};
use serde_json::{Value, json};

use super::endpoint::{ask_endpoint, endpoint, open_to};
use super::flow::{each, of_type};
use super::run::{call, screen_with, user};
use super::stream::interrupts_in;
use super::values::{items, joined};

/// One thread at one endpoint.
pub struct Talk {
    pub endpoint: Endpoint,
    pub thread: &'static str,
}

impl Talk {
    pub fn new(source: impl EventSource + 'static, thread: &'static str) -> Self {
        Self {
            endpoint: endpoint(source),
            thread,
        }
    }

    /// With the scope `tenant-a`.
    pub fn scoped(source: impl EventSource + 'static, thread: &'static str) -> Self {
        let endpoint = open_to(source, "tenant-a").build().expect("an endpoint");
        Self { endpoint, thread }
    }

    /// With a real agent and a store.
    pub fn kept(client: &FakeClient, tools: Vec<Tool>, thread: &'static str) -> Self {
        let options = AgUiOptions::new().snapshots(MemorySnapshots::new());
        Self::scoped(screen_with(client, tools, options), thread)
    }

    /// The events of a request with these fields.
    pub async fn send(&self, fields: &Value) -> Value {
        let input = joined(&[json!({"threadId": self.thread}), fields.clone()]);
        ask_endpoint(&self.endpoint, &input).await
    }

    pub async fn say(&self, text: &str) -> Value {
        self.send(&user(text)).await
    }

    /// The events of a run that must ask. Gives its questions.
    pub async fn ask(&self, text: &str) -> Value {
        interrupts_in(&self.say(text).await)
    }

    /// Answers questions, and says nothing else.
    pub async fn resume(&self, answers: &[Value]) -> Value {
        self.send(&json!({"messages": [], "resume": answers})).await
    }
}

/// `{"interruptId": id, "status": "resolved", "payload": payload}`
pub fn answer(id: impl Into<Value>, payload: &Value) -> Value {
    json!({"interruptId": id.into(), "status": "resolved", "payload": payload})
}

pub fn agree(id: impl Into<Value>) -> Value {
    answer(id, &json!({"approved": true}))
}

pub fn disagree(id: impl Into<Value>) -> Value {
    answer(id, &json!({"approved": false}))
}

pub fn cancel(id: impl Into<Value>) -> Value {
    json!({"interruptId": id.into(), "status": "cancelled"})
}

/// `[(event["toolCallId"], event["content"])]` of the results.
pub fn results_in(events: &Value) -> Value {
    let results = of_type(events, "TOOL_CALL_RESULT");
    let result = |event: &Value| json!([event["toolCallId"], event["content"]]);
    items(&results).map(result).collect()
}

/// The codes of the errors.
pub fn codes(events: &Value) -> Value {
    each(&of_type(events, "RUN_ERROR"), "code")
}

/// A call with its own id, as a service with ids for its calls gives it.
pub fn call_with_id(id: &str, name: &str, call_id: &str, arguments: impl Into<Value>) -> Value {
    joined(&[call(name, call_id, arguments), json!({"id": id})])
}

/// The model service asks before it runs its own tool.
pub fn hosted_question(id: &str, name: &str, call_id: &str) -> Value {
    let label = json!({"additional_properties": {"server_label": "remote"}});
    let call = joined(&[call(name, call_id, "{}"), label]);
    json!({"type": "function_approval_request", "id": id, "function_call": call, "user_input_request": true})
}

/// The tools of a test write here what they did.
#[derive(Clone, Default)]
pub struct Ran(Arc<Mutex<Vec<String>>>);

impl Ran {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn log(&self, text: impl Into<String>) {
        self.0.lock().unwrap().push(text.into());
    }

    /// Everything so far.
    pub fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// A tool that needs a person. It writes `name:value`, and answers `<says> <value>`.
    pub fn guarded(&self, name: &str, arguments: &[&str], says: &str) -> Tool {
        self.free(name, arguments, says).needs_approval()
    }

    /// The same without a person.
    pub fn free(&self, name: &str, arguments: &[&str], says: &str) -> Tool {
        let (ran, label, says) = (self.clone(), name.to_owned(), says.to_owned());
        tool(name, arguments, move |values: &JsonMap| {
            let mut said = says.clone();
            let mut line = label.clone();
            for value in values.values().filter_map(Value::as_str) {
                line = format!("{line}:{value}");
                said = format!("{said} {value}");
            }
            ran.log(line);
            said
        })
    }
}

/// `MiddlewareFailure(text)`
pub fn denied(text: &str) -> Error {
    Error::new(ErrorKind::MiddlewareFailure, text.to_owned())
}

pub fn abort(text: &str) -> ToolError {
    ToolError::Abort(denied(text))
}

/// An agent that a test can replace between two requests.
#[derive(Clone)]
pub struct Changing {
    info: AgentInfo,
    now: Arc<Mutex<Arc<dyn Agent>>>,
}

impl Changing {
    pub fn new(agent: impl Agent + 'static) -> Self {
        Self {
            info: agent.info().clone(),
            now: Arc::new(Mutex::new(Arc::new(agent))),
        }
    }

    pub fn set(&self, agent: impl Agent + 'static) {
        *self.now.lock().unwrap() = Arc::new(agent);
    }

    fn agent(&self) -> Arc<dyn Agent> {
        Arc::clone(&self.now.lock().unwrap())
    }
}

impl Agent for Changing {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn tools(&self) -> Vec<Tool> {
        self.agent().tools()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.agent().respond(request)
    }
}
