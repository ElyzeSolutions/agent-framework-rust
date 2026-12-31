//! Agents with tools that need a person.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, Content, JsonMap, Message, Role,
};
use agent_framework_core::{Session, Tool, ToolError, keys};
use agent_framework_testkit::{Act, ActingAgent, FakeClient, Reply, tool};
use serde_json::{Value, json};

pub(crate) const CONSENT_LINK: &str = "https://test.consent.azure-apihub.net/authorize";

/// The tools that ran, with their path.
#[derive(Clone, Default)]
pub(crate) struct Executed(Arc<Mutex<Vec<String>>>);

impl Executed {
    pub(crate) fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

pub(crate) fn call(name: &str, id: &str, path: &str) -> Content {
    Content::function_call(id, name, json!({"path": path}).to_string())
}

/// A tool that needs an approval.
pub(crate) fn careful(name: &'static str, executed: &Executed) -> Tool {
    let executed = executed.clone();
    let run = move |values: &JsonMap| {
        let path = values["path"].as_str().unwrap();
        executed.0.lock().unwrap().push(format!("{name}:{path}"));
        "done".to_owned()
    };
    tool(name, &["path"], run).needs_approval()
}

/// A tool that the caller runs.
pub(crate) fn lookup() -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    Tool::declaration("lookup", "lookup", schema)
}

/// A tool that needs a consent at this place.
pub(crate) fn connect(link: &'static str) -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema("connect", "", schema, move |_: JsonMap, _| {
        let needs = ToolError::NeedsInput(vec![Content::consent_request(link)]);
        std::future::ready(Err::<String, _>(needs))
    })
}

pub(crate) fn agent(client: &FakeClient, tools: Vec<Tool>) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).name("agent");
    agent.tools(tools).build().unwrap()
}

/// The model asks for one file, and then it is done.
pub(crate) fn deleting() -> FakeClient {
    let first = vec![
        Content::text("I will delete it. "),
        call("delete_file", "call-1", "/tmp/a"),
    ];
    script([first, vec![Content::text("Deleted.")]])
}

pub(crate) fn script(steps: impl IntoIterator<Item = Vec<Content>>) -> FakeClient {
    let answers = steps.into_iter().map(agent_framework_testkit::answer);
    FakeClient::new(answers.map(|answer: ChatResponse| Reply::from(answer)))
}

pub(crate) fn has_keys(value: &Value, keys: &[&str]) -> bool {
    let value = value.as_object().unwrap();
    value.len() == keys.len() && keys.iter().all(|key| value.contains_key(*key))
}

/// Puts questions of tools into a session, as a run does it that waits for a person.
fn ask_in(session: Option<&Session>, questions: &[Content]) {
    let record = json!({"pending_approval_requests": questions});
    session.unwrap().set(keys::APPROVALS, record);
}

/// An agent that gives a text and a question only in its last answer, after these updates. After a yes it is done.
pub(crate) fn asking_at_its_end(before: Vec<AgentResponseUpdate>) -> ActingAgent {
    let question = Content::approval_request("ask-1", call("delete_file", "call-1", "/tmp/a"));
    let contents = vec![Content::text("I will delete it."), question.clone()];
    let answer = AgentResponse::new(vec![Message::new(Role::ASSISTANT, contents)]);
    let asks = Act::decide(move |request| {
        ask_in(request.session.as_ref(), std::slice::from_ref(&question));
        Act::Both(before.clone(), Box::new(answer.clone()))
    });
    ActingAgent::new(asks).then(Act::decide(|request| {
        ask_in(request.session.as_ref(), &[]);
        let contents = request.input.iter().flat_map(|message| &message.contents);
        let mut answers = contents.filter_map(Content::as_approval_response);
        let is_yes = answers.any(|answer| answer.approved);
        Act::say(if is_yes {
            "Deleted."
        } else {
            "Nobody said yes."
        })
    }))
}
