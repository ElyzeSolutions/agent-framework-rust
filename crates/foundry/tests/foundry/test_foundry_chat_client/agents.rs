use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Arguments, ContentKind, Error};
use agent_framework_core::{AgentExt as _, ChatClient, Session};
use agent_framework_foundry::{FoundryChatClient, FoundryProject};
use agent_framework_openai::client::{Environment, OpenAiChatClient};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use futures_util::StreamExt as _;
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use tokio::sync::Barrier;

use crate::answers::{body, with};
use crate::foundry::{client, client_of};
use crate::requests::{Service, run};

#[test]
fn test_agent_accepts_foundry_chat_clients() {
    let agent = ChatAgent::builder(client()).instructions("test agent");
    let agent = agent.build().unwrap();
    assert_eq!(agent.client().info().provider, "azure.ai.foundry");
    let part = json!({"type": "output_text", "text": "Hi", "annotations": []});
    let output = json!([{"type": "message", "id": "m", "content": [part]}]);
    let service = Service::with(StatusCode::OK, &with(json!({"output": output})));
    let agent = ChatAgent::builder(client_of(&service)).instructions("test agent");
    let agent = agent.build().unwrap();
    let answer = run(async { agent.run("Hello").await }).unwrap();
    assert_eq!(answer.text(), "Hi");
    assert_eq!(service.body()["instructions"], "test agent");
}

/// Answers two requests only when both are there.
#[derive(Clone)]
struct Both {
    seen: Arc<Mutex<Vec<Value>>>,
    door: Arc<Barrier>,
}

impl Both {
    fn new() -> Self {
        Self {
            seen: Arc::default(),
            door: Arc::new(Barrier::new(2)),
        }
    }

    fn requests(&self, marker: &str) -> Vec<Value> {
        let seen = self.seen.lock().unwrap();
        let own = seen
            .iter()
            .filter(|body| body["previous_response_id"] == format!("previous-{marker}"));
        own.cloned().collect()
    }
}

fn answer(marker: &str) -> Value {
    let part = json!({
        "type": "output_text",
        "text": format!("response for {marker}"),
        "annotations": [],
        "logprobs": [],
    });
    let mut answer = with(json!({
        "id": format!("response-{marker}"),
        "output": [call(marker, &arguments(marker), "completed"), {
            "id": format!("message-{marker}"),
            "type": "message",
            "role": "assistant",
            "status": "completed",
            "content": [part],
        }],
    }));
    answer["object"] = "response".into();
    answer
}

fn arguments(marker: &str) -> String {
    json!({"prompt": marker}).to_string()
}

fn call(marker: &str, arguments: &str, status: &str) -> Value {
    json!({
        "id": format!("function-{marker}"),
        "type": "function_call",
        "call_id": format!("call-{marker}"),
        "name": "remote_lookup",
        "arguments": arguments,
        "status": status,
    })
}

fn events(marker: &str) -> String {
    body(&[
        json!({
            "type": "response.output_item.added",
            "output_index": 0,
            "item": call(marker, "", "in_progress"),
        }),
        json!({
            "type": "response.function_call_arguments.delta",
            "item_id": format!("function-{marker}"),
            "output_index": 0,
            "delta": arguments(marker),
        }),
        json!({
            "type": "response.output_text.delta",
            "content_index": 0,
            "delta": format!("response for {marker}"),
            "item_id": format!("message-{marker}"),
            "output_index": 1,
        }),
        json!({"type": "response.completed", "response": answer(marker)}),
    ])
}

impl Transport for Both {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        self.seen.lock().unwrap().push(body.clone());
        Box::pin(async move {
            let limit = Duration::from_secs(5);
            let both = tokio::time::timeout(limit, self.door.wait()).await;
            both.expect("the two requests did not overlap");
            let marker = match body["previous_response_id"].as_str() {
                Some("previous-first") => "first",
                _ => "second",
            };
            let text = if body["stream"] == true {
                events(marker)
            } else {
                answer(marker).to_string()
            };
            let body = Body::full(text);
            Ok(TransportResponse::new(
                StatusCode::OK,
                HeaderMap::new(),
                body,
            ))
        })
    }
}

/// The text, the calls with their arguments, and the id that continues the conversation.
type Seen = (String, Vec<(String, Value)>, Option<Value>);

async fn run_agent(client: Arc<dyn ChatClient>, prompt: &str, stream: bool) -> Result<Seen, Error> {
    let agent = ChatAgent::builder_with(client).tool_loop(|config| config.is_enabled = false);
    let agent = agent.build()?;
    let session = Session::new();
    session.set_service_id(Some(format!("previous-{prompt}").into()));
    let run = agent.run(prompt).session(&session);
    let answer = if stream {
        let mut stream = run.stream();
        let mut text = String::new();
        while let Some(update) = stream.next().await {
            text.push_str(&update?.text());
        }
        assert_eq!(text, format!("response for {prompt}"));
        stream.finish().await?
    } else {
        run.await?
    };
    let contents = answer.messages.iter().flat_map(|it| &it.contents);
    let calls = contents.filter_map(|content| match &content.kind {
        ContentKind::FunctionCall(call) => {
            let arguments = call.arguments.as_ref().map(Arguments::to_map);
            Some((
                call.call_id.clone(),
                Value::from(arguments.unwrap_or_default()),
            ))
        }
        _ => None,
    });
    Ok((answer.text(), calls.collect(), session.service_id()))
}

#[test]
fn test_shared_chat_client_keeps_concurrent_agent_runs_isolated() {
    for (first_stream, second_stream) in [(false, false), (true, true), (true, false)] {
        for is_foundry in [true, false] {
            let both = Both::new();
            let client: Arc<dyn ChatClient> = if is_foundry {
                let project = FoundryProject::from_transport(both.clone());
                let client = FoundryChatClient::builder().model("test-model");
                Arc::new(client.project(project).build().unwrap())
            } else {
                let client = OpenAiChatClient::builder().environment(Environment::empty());
                let client = client.model("test-model").transport(both.clone());
                Arc::new(client.build().unwrap())
            };
            let runs = run(async {
                tokio::join!(
                    run_agent(Arc::clone(&client), "first", first_stream),
                    run_agent(Arc::clone(&client), "second", second_stream),
                )
            });
            for (marker, other, seen) in [("first", "second", runs.0), ("second", "first", runs.1)]
            {
                let (text, calls, service_id) = seen.unwrap();
                assert_eq!(text, format!("response for {marker}"));
                assert_eq!(
                    calls,
                    [(
                        format!("call-{marker}"),
                        serde_json::from_str(&arguments(marker)).unwrap()
                    )]
                );
                assert_eq!(service_id, Some(format!("response-{marker}").into()));
                let requests = both.requests(marker);
                assert_eq!(requests.len(), 1);
                assert!(!requests[0].to_string().contains(other));
            }
        }
    }
}
