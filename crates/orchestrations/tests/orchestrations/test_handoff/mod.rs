//! `test_handoff.py`

mod approvals;
mod autonomous;
mod building;
mod clones;
mod conversation;
mod provenance;
mod routing;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{Content, ContentKind, Message};
use agent_framework_orchestrations::{
    HANDOFF_SENT, HandoffAgentUserRequest, HandoffSentEvent, handoff_tool_name,
};
use agent_framework_testkit::{FakeClient, Reply, answer};
use agent_framework_workflows::{RequestInfo, WorkflowEvent};

/// The call that gives the conversation to this agent.
pub fn handoff(target: &str, call_id: &str) -> Content {
    Content::function_call(call_id, handoff_tool_name(target), "{}")
}

/// A model that always gives the conversation to `target`, or to nobody, and says its name.
pub fn model(name: &str, target: Option<&str>) -> FakeClient {
    let steps: Vec<Option<&str>> = vec![target; 60];
    steps_of(name, steps)
}

/// A model that does these steps, and then answers without a handoff.
pub fn steps_of<'a>(name: &str, steps: impl IntoIterator<Item = Option<&'a str>>) -> FakeClient {
    let replies = steps.into_iter().enumerate().map(|(index, target)| {
        let call = target.map(|target| handoff(target, &format!("{name}-handoff-{index}")));
        let text = Content::text(format!("{name} reply"));
        Reply::from(answer(call.into_iter().chain([text]).collect()))
    });
    FakeClient::new(replies)
}

/// An agent with the settings that a handoff needs.
pub fn built(client: &FakeClient, name: &str) -> ChatAgentBuilder {
    let agent = ChatAgent::builder(client.clone()).id(name).name(name);
    agent.save_each_call(true)
}

pub fn agent(client: &FakeClient, name: &str) -> ChatAgent {
    built(client, name).build().unwrap()
}

/// An agent that always gives the conversation to `target`, or to nobody.
pub fn mock(name: &str, target: Option<&str>) -> ChatAgent {
    agent(&model(name, target), name)
}

/// All open questions of a run.
pub fn asked(events: &[WorkflowEvent]) -> Vec<&RequestInfo> {
    let requests = events.iter().filter_map(|event| match event {
        WorkflowEvent::Request(request) => Some(request),
        _ => None,
    });
    requests.collect()
}

/// The one question to the person, and the text of the agent that asks.
pub fn user_question(events: &[WorkflowEvent]) -> (&RequestInfo, String) {
    let requests = asked(events);
    assert_eq!(requests.len(), 1);
    let question: HandoffAgentUserRequest = requests[0].data.get().unwrap();
    (requests[0], question.agent_response.text())
}

/// The handoffs of a run: from whom to whom.
pub fn sent(events: &[WorkflowEvent]) -> Vec<(String, String)> {
    let handoffs = events.iter().filter_map(|event| match event {
        WorkflowEvent::Custom { name, data, .. } if name == HANDOFF_SENT => {
            let event: HandoffSentEvent = data.get().unwrap();
            Some((event.source, event.target))
        }
        _ => None,
    });
    handoffs.collect()
}

/// The messages that a model got.
pub fn received(client: &FakeClient, request: usize) -> Vec<Message> {
    let requests = client.requests();
    requests[request].messages.visible().cloned().collect()
}

/// The ids of the calls and of the results in a request to a model.
pub fn call_ids(client: &FakeClient, request: usize) -> (Vec<String>, Vec<String>) {
    let (mut calls, mut results) = (Vec::new(), Vec::new());
    for message in received(client, request) {
        for content in &message.contents {
            match &content.kind {
                ContentKind::FunctionCall(call) => calls.push(call.call_id.clone()),
                ContentKind::FunctionResult(result) => results.push(result.call_id.clone()),
                _ => {}
            }
        }
    }
    (calls, results)
}
