//! Agents of different clients that share a session.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Result};
use agent_framework_core::{AgentExt as _, ChatOptions, Session};
use agent_framework_openai::client::{Environment, OpenAiChatClient};
use agent_framework_openai::completions::OpenAiChatCompletionClient;
use agent_framework_testkit::{contents, in_time, saved_history, tool};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

/// A service that gives these answers, one for each request.
#[derive(Clone)]
struct Script {
    answers: Arc<Mutex<VecDeque<Value>>>,
    bodies: Arc<Mutex<Vec<Value>>>,
}

impl Script {
    fn new(answers: impl IntoIterator<Item = Value>) -> Self {
        Self {
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
            bodies: Arc::default(),
        }
    }

    fn last_body(&self) -> Value {
        self.bodies.lock().unwrap().last().unwrap().clone()
    }
}

impl Transport for Script {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let body = serde_json::from_slice(&request.body).unwrap();
        self.bodies.lock().unwrap().push(body);
        let answer = self.answers.lock().unwrap().pop_front().unwrap();
        let body = Body::full(answer.to_string());
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), body);
        Box::pin(async { Ok(answer) })
    }
}

fn response(id: &str, item: &Value) -> Value {
    json!({
        "id": id,
        "object": "response",
        "model": "test-model",
        "created_at": 1_000_000_000,
        "status": "completed",
        "metadata": {},
        "output": [item],
    })
}

/// The first item of a list whose field has this value.
fn find<'a>(items: &'a Value, field: &str, value: &str) -> &'a Value {
    let mut items = items.as_array().unwrap().iter();
    items.find(|item| item[field] == value).unwrap()
}

#[tokio::test]
async fn test_shared_local_storage_cross_provider_responses_history_does_not_leak_fc_id() {
    let call = json!({
        "type": "function_call",
        "id": "fc_provider123",
        "call_id": "call_1",
        "name": "search_hotels",
        "arguments": "{\"city\": \"Paris\"}",
        "status": "completed",
    });
    let text = json!({
        "type": "message",
        "id": "msg_1",
        "role": "assistant",
        "status": "completed",
        "content": [{"type": "output_text", "text": "Hotel Lutetia is the cheapest option.", "annotations": []}],
    });
    let responses = Script::new([response("resp_1", &call), response("resp_2", &text)]);
    let client = OpenAiChatClient::builder().environment(Environment::empty());
    let client = client.model("test-model").transport(responses.clone());
    let search = tool("search_hotels", &["city"], |arguments| {
        format!("Found 3 hotels in {}", arguments["city"].as_str().unwrap())
    });
    let agent = ChatAgent::builder(client.build().unwrap()).tools(search);
    let agent = agent.options(&ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    });
    let agent = agent.build().unwrap();
    let session = Session::new();
    let answer = agent.run("Find me a hotel in Paris").session(&session);
    let answer = in_time(answer).await.unwrap();
    assert_eq!(answer.text(), "Hotel Lutetia is the cheapest option.");

    let history = saved_history(&session);
    let saved = contents(&history).into_iter();
    let mut saved = saved.filter(|content| content.as_function_call().is_some());
    let saved: &Content = saved.next().unwrap();
    assert_eq!(saved.additional_properties["fc_id"], "fc_provider123");
    let replay = responses.last_body();
    let replay = find(&replay["input"], "type", "function_call");
    assert_eq!(replay["id"], "fc_provider123");

    let completions = Script::new([json!({
        "id": "chatcmpl-test",
        "object": "chat.completion",
        "created": 1_234_567_890,
        "model": "gpt-4o-mini",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "The cheapest option is still Hotel Lutetia."},
            "finish_reason": "stop",
        }],
    })]);
    let client = OpenAiChatCompletionClient::builder().environment(Environment::empty());
    let client = client.model("test-model").transport(completions.clone());
    let agent = ChatAgent::builder(client.build().unwrap()).build().unwrap();
    let answer = agent.run("Which option is cheapest?").session(&session);
    let answer = in_time(answer).await.unwrap();
    assert_eq!(answer.text(), "The cheapest option is still Hotel Lutetia.");

    let body = completions.last_body();
    let messages = body["messages"].as_array().unwrap().iter();
    let mut calls = messages.filter(|message| message["tool_calls"].is_array());
    let call = &calls.next().unwrap()["tool_calls"][0];
    assert_eq!(call["id"], "call_1");
    assert_eq!(call["function"]["name"], "search_hotels");
    let result = find(&body["messages"], "role", "tool");
    assert_eq!(result["tool_call_id"], "call_1");
    assert_eq!(result["content"], "Found 3 hotels in Paris");
    assert!(!body.to_string().contains("fc_provider123"));
}
