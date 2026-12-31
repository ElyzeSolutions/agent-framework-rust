//! Middleware of a client and of one request, in the tool loop. The tests with an agent are open until there is an agent.

mod injection;
mod injection_and_service;
mod model_calls;
mod tool_calls;

use agent_framework_core::ChatRequest;
use agent_framework_core::types::{ChatResponse, Content, Message};
use agent_framework_testkit::FakeClient;

use super::chains::{Log, Logs};

fn logs(log: &Log, name: &'static str) -> Logs {
    Logs {
        log: log.clone(),
        name,
    }
}

/// The texts of the messages of a request.
fn texts(request: &ChatRequest) -> Vec<String> {
    request.messages.visible().map(Message::text).collect()
}

/// The texts of all requests that a client got.
fn requests(client: &FakeClient) -> Vec<Vec<String>> {
    client.requests().iter().map(texts).collect()
}

/// The conversations of the service in all requests that a client got.
fn conversations(client: &FakeClient) -> Vec<Option<String>> {
    let requests = client.requests().into_iter();
    requests
        .map(|request| request.options.conversation_id)
        .collect()
}

/// The same answer in this conversation of the service.
fn with_conversation(mut response: ChatResponse, id: &str) -> ChatResponse {
    response.conversation_id = Some(id.to_owned());
    response
}

/// A call that the service ran itself.
fn hosted_call() -> Content {
    let mut call = Content::function_call("hosted-call", "hosted_search", r#"{"query": "docs"}"#);
    if let Some(call) = call.as_function_call_mut() {
        call.informational_only = true;
    }
    call
}
