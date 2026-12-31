//! `TestReasoningHostedMcpReplay`: the service keeps nothing, so it gets the reasoning and the call of its own tool back.

use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_compaction::SlidingWindowStrategy;
use agent_framework_core::{ChatOptions, Compaction, Environment, Tool};
use agent_framework_foundry::chat::FoundryChatClient;
use agent_framework_foundry::project::FoundryProject;
use agent_framework_foundry::tools::{HostedMcpServer, McpApproval};
use agent_framework_testkit::{FakeTransport, HttpReply};
use http::StatusCode;
use serde_json::{Value, json};

use crate::support::models::shared;
use crate::support::{Caller, host_of, map, of_type};

const REASONING: &str = "rs_576d207b35d96b3200pkcXkMwXAij920Wcv7WhRXiMPiLdOA63";
const FOUND: &str = "Microsoft Agent Framework";

fn message(id: &str) -> Value {
    json!({
        "id": id, "type": "message", "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": FOUND, "annotations": []}],
    })
}

/// The events of an answer with these items.
fn events(id: &str, output: &[Value]) -> HttpReply {
    let mut events = Vec::new();
    for (index, item) in output.iter().enumerate() {
        let mut started = item.clone();
        started["status"] = "in_progress".into();
        let (added, done) = ("response.output_item.added", "response.output_item.done");
        events.push(json!({"type": added, "output_index": index, "item": started}));
        events.push(json!({"type": done, "output_index": index, "item": item}));
    }
    events.push(json!({"type": "response.completed", "response": {
        "id": id, "created_at": 0, "model": "gpt-5.4", "object": "response", "output": output,
        "parallel_tool_calls": true, "tool_choice": "auto", "tools": [], "status": "completed",
    }}));
    let numbered = events.iter_mut().enumerate().map(|(number, event)| {
        event["sequence_number"] = number.into();
        format!("data: {event}\n\n")
    });
    let body: String = numbered.collect();
    let reply = HttpReply::status(StatusCode::OK, body + "data: [DONE]\n\n");
    reply.with_header("content-type", "text/event-stream")
}

/// The items of this type in the input of a request.
fn input(body: &Value, kind: &str) -> Vec<Value> {
    of_type(body["input"].as_array().unwrap(), kind)
}

/// A model that looks something up, and that refuses a second request without the complete pair.
fn service() -> FakeTransport {
    let count = AtomicUsize::new(0);
    FakeTransport::new().otherwise(HttpReply::decide(move |request| {
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            let reasoning = json!({
                "type": "reasoning", "id": REASONING, "encrypted_content": "encrypted-reasoning",
                "summary": [{"type": "summary_text", "text": "The MCP server has the answer."}],
            });
            let call = json!({
                "type": "mcp_call", "id": "mcp_paired", "name": "microsoft_docs_search",
                "arguments": "{\"query\":\"Agent Framework overview\"}", "server_label": "Microsoft_Learn",
                "output": FOUND, "status": "completed",
            });
            return events("resp_first", &[reasoning, call, message("msg_first")]);
        }
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let [reasoning, calls] = ["reasoning", "mcp_call"].map(|kind| input(&body, kind));
        let is_whole = reasoning.len() == 1
            && reasoning[0]["encrypted_content"] == "encrypted-reasoning"
            && calls.len() == 1
            && calls[0]["output"] == FOUND;
        if is_whole {
            return events("resp_second", &[message("msg_second")]);
        }
        let error = json!({"error": {
            "message": "The request has not the complete pair.",
            "type": "invalid_request_error", "code": "invalid_request_error",
        }});
        HttpReply::status(StatusCode::BAD_REQUEST, error.to_string())
    }))
}

#[tokio::test]
async fn test_second_turn_replays_mcp_call_with_encrypted_reasoning() {
    let service = service();
    let client = FoundryChatClient::builder()
        .environment(Environment::empty())
        .project(FoundryProject::from_transport(service.clone()))
        .model("gpt-5.4");
    let learn = HostedMcpServer {
        name: "Microsoft Learn".to_owned(),
        url: Some("https://learn.microsoft.com/api/mcp".to_owned()),
        allowed_tools: Some(vec!["microsoft_docs_search".to_owned()]),
        approval: Some(McpApproval::Never),
        ..HostedMcpServer::default()
    };
    let options = ChatOptions {
        store: Some(false),
        extra: map(json!({
            "reasoning": {"effort": "low", "summary": "auto"},
            "include": ["reasoning.encrypted_content"],
        })),
        ..ChatOptions::default()
    };
    let agent = ChatAgent::builder(client.build().unwrap())
        .instructions("Always use the Microsoft Learn MCP tool to answer documentation questions.")
        .tools(Tool::try_from(learn).unwrap())
        .compaction(Compaction::new(SlidingWindowStrategy::new(4).unwrap()))
        .options(&options);
    let caller = Caller::local(host_of(shared(agent.build().unwrap())));

    let first = caller.say("Find the title of the overview.", false).await;
    let reasoning = first.output_of("reasoning");
    assert_eq!(reasoning[0]["id"], REASONING);
    assert_eq!(reasoning[0]["encrypted_content"], "encrypted-reasoning");
    assert_eq!(first.output_of("mcp_call").len(), 1);

    let question = "Which framework did you look up?";
    caller.follow(question, false, &first).await.complete();
    let bodies = service.bodies();
    assert_eq!(bodies.len(), 2);
    let include = bodies[0]["include"].as_array().unwrap();
    assert!(include.contains(&json!("reasoning.encrypted_content")));
    let reasoning = input(&bodies[1], "reasoning");
    assert_eq!(reasoning.len(), 1);
    assert_eq!(reasoning[0]["id"], REASONING);
    assert_eq!(reasoning[0]["encrypted_content"], "encrypted-reasoning");
    let calls = input(&bodies[1], "mcp_call");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["id"], "mcp_paired");
    assert_eq!(calls[0]["output"], FOUND);
}
