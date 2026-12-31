//! Models and runs for the tests of handoffs.

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{Content, Message};
use agent_framework_orchestrations::{HandoffAgentUserRequest, HandoffBuilder};
use agent_framework_testkit::{FakeClient, Reply, answer};
use agent_framework_workflows::{RequestInfo, WorkflowEvent};

use crate::common::streamed;

/// The model gives the conversation to this agent, without a text.
pub fn gives(target: &str, call_id: &str) -> Reply {
    answer(vec![hands(target, call_id)]).into()
}

pub fn hands(target: &str, call_id: &str) -> Content {
    Content::function_call(call_id, format!("handoff_to_{target}"), "{}")
}

pub fn built(client: &FakeClient, name: &str) -> ChatAgentBuilder {
    let agent = ChatAgent::builder(client.clone()).id(name).name(name);
    agent.save_each_call(true)
}

pub fn agent(client: &FakeClient, name: &str) -> ChatAgent {
    built(client, name).build().unwrap()
}

/// A team of these agents that starts with the first one.
pub fn team<'a>(agents: impl IntoIterator<Item = (&'a str, &'a FakeClient)>) -> HandoffBuilder {
    let agents = agents.into_iter().map(|(name, client)| agent(client, name));
    let agents: Vec<ChatAgent> = agents.collect();
    HandoffBuilder::new(&agents).start_agent(&agents[0])
}

/// The messages that a model got.
pub fn received(client: &FakeClient, request: usize) -> Vec<Message> {
    let requests = client.requests();
    requests[request].messages.visible().cloned().collect()
}

pub fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

/// The calls and the results of tools, as `call:id` and `result:id`.
pub fn tools(messages: &[Message]) -> Vec<String> {
    let contents = messages.iter().flat_map(|one| &one.contents);
    let tools = contents.filter_map(|content| {
        if let Some(call) = content.as_function_call() {
            return Some(format!("call:{}", call.call_id));
        }
        let result = content.as_function_result()?;
        Some(format!("result:{}", result.call_id))
    });
    tools.collect()
}

pub async fn run(builder: &HandoffBuilder, input: &str) -> Vec<WorkflowEvent> {
    streamed(builder.build().unwrap().run(input.to_owned())).await
}

/// The one open question of a run.
pub fn question(events: &[WorkflowEvent]) -> RequestInfo {
    let mut open = events.iter().filter_map(|event| match event {
        WorkflowEvent::Request(request) => Some(request.clone()),
        _ => None,
    });
    let found = open.next().unwrap();
    assert!(open.next().is_none());
    found
}

/// The agent that asks the person, and what it said.
pub fn asks(events: &[WorkflowEvent]) -> (String, String) {
    let request = question(events);
    let data: HandoffAgentUserRequest = request.data.get().unwrap();
    let source = String::from(&*request.source_executor_id);
    (source, data.agent_response.text())
}

pub fn pair(one: &str, two: &str) -> (String, String) {
    (one.to_owned(), two.to_owned())
}
