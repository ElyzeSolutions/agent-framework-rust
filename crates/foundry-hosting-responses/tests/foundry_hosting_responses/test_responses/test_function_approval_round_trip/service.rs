//! Questions of a tool that runs at the service of the model.

use std::fmt::Write as _;

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_core::History;
use agent_framework_core::types::{AgentResponse, Content, Message};
use agent_framework_foundry_hosting_responses::HistorySource;
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_testkit::{Act, FakeTransport, HttpReply};
use serde_json::{Value, json};

use super::parse_if;
use crate::support::approvals::{decide, pending, question, storing};
use crate::support::crash::crash;
use crate::support::models::kept;
use crate::support::{Caller, ask_in, content};
use crate::test_responses::test_agent_session_persistence::provider::{
    ID, WORK, Work, assert_done, begun, is_first, say, session, start, texts,
};

/// The events of one answer. Without an item at the end, the service breaks.
fn events(output: &Value, is_stored: bool, is_broken: bool) -> HttpReply {
    let state = |status: &str, output: Value| {
        json!({
            "id": "resp_hosted", "object": "response", "created_at": 1_700_000_000, "model": "test-model",
            "status": status, "output": output, "store": is_stored,
            "conversation": is_stored.then(|| json!({"id": "conv_hosted"})),
        })
    };
    let mut added = output.clone();
    if added["type"] == "message" {
        added["content"] = json!([]);
    }
    let mut events = vec![
        json!({"type": "response.created", "response": state("in_progress", json!([]))}),
        json!({"type": "response.output_item.added", "output_index": 0, "item": added}),
    ];
    if output["type"] == "message" {
        events.push(json!({
            "type": "response.output_text.delta", "item_id": output["id"], "output_index": 0, "content_index": 0,
            "delta": "done", "logprobs": [],
        }));
    }
    if is_broken {
        events.push(json!({"type": "error", "code": "server_error", "message": "provider failed", "param": null}));
    } else {
        events
            .push(json!({"type": "response.output_item.done", "output_index": 0, "item": output}));
        events.push(
            json!({"type": "response.completed", "response": state("completed", json!([output]))}),
        );
    }
    let mut body = String::new();
    for (index, mut event) in events.into_iter().enumerate() {
        event["sequence_number"] = json!(index);
        let kind = event["type"].as_str().unwrap();
        write!(body, "event: {kind}\ndata: {event}\n\n").unwrap();
    }
    HttpReply::status(http::StatusCode::OK, body).with_header("content-type", "text/event-stream")
}

/// The first answer is a question, and each later one a text.
fn service(is_broken: bool) -> FakeTransport {
    let asked = json!({
        "type": "mcp_approval_request", "id": "provider-approval", "arguments": "{\"path\": \"/safe\"}",
        "name": "delete_file", "server_label": "hosted-tools",
    });
    let done = json!({
        "type": "message", "id": "msg_hosted", "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": "done", "annotations": [], "logprobs": []}],
    });
    let reply = move |output: Value, is_broken: bool| {
        HttpReply::decide(move |request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            events(&output, body["store"] != false, is_broken)
        })
    };
    FakeTransport::new()
        .reply(reply(asked, is_broken))
        .otherwise(reply(done, false))
}

fn agent(transport: &FakeTransport, is_stored: bool, with_history: bool) -> ChatAgent {
    let client = OpenAiChatClient::builder()
        .model("test-model")
        .api_key("test-key");
    let client = client.transport(transport.clone()).build().unwrap();
    let agent = ChatAgent::builder(client).options(&storing(is_stored));
    let agent = if with_history {
        agent.provider(History::new(SessionHistory::new()))
    } else {
        agent
    };
    agent.build().unwrap()
}

async fn assert_replayed(
    history: HistorySource,
    [is_kept, is_stream, approved, with_parser]: [bool; 4],
) {
    let transport = service(false);
    let agent = agent(&transport, is_kept, history == HistorySource::Agent);
    let (host, _) = kept(agent, history);
    let host = if history == HistorySource::Host {
        host.most_history_items(1)
    } else {
        host
    };
    let caller = Caller::local(parse_if(host, with_parser));
    let first = caller.say("Hello", is_stream).await;
    first.complete();
    let answer = vec![decide(&first.question(), approved)];
    caller.reply_to(&first, answer, is_stream).await.complete();
    let bodies = transport.bodies();
    assert_eq!(bodies.len(), 2);
    let last = &bodies[1];
    let items = last["input"].as_array().unwrap().iter();
    let controls = items.filter(|item| {
        item["type"]
            .as_str()
            .is_some_and(|kind| kind.starts_with("mcp_approval"))
    });
    let mut expected = vec![json!({
        "type": "mcp_approval_response", "approval_request_id": "provider-approval", "approve": approved,
    })];
    if !is_kept {
        expected.insert(0, json!({
            "type": "mcp_approval_request", "id": "provider-approval", "arguments": "{\"path\": \"/safe\"}",
            "name": "delete_file", "server_label": "hosted-tools",
        }));
    }
    assert_eq!(controls.cloned().collect::<Vec<_>>(), expected);
    assert_eq!(last["store"] != false, is_kept);
    let conversation = if is_kept {
        json!("conv_hosted")
    } else {
        Value::Null
    };
    assert_eq!(last["conversation"], conversation);
}

#[tokio::test]
async fn test_hosted_approval_replays_only_with_the_owner_of_history() {
    let sources = [
        (HistorySource::Host, false),
        (HistorySource::InferenceService, true),
        (HistorySource::Agent, true),
        (HistorySource::Agent, false),
    ];
    for (history, is_kept) in sources {
        for is_stream in [false, true] {
            for approved in [false, true] {
                for with_parser in [false, true] {
                    assert_replayed(history, [is_kept, is_stream, approved, with_parser]).await;
                }
            }
        }
    }
}

#[tokio::test]
async fn test_failed_native_finalization_does_not_publish_approval() {
    for is_stream in [false, true] {
        let transport = service(true);
        let (host, sessions) = kept(agent(&transport, false, false), HistorySource::Host);
        let reply = Caller::local(host).say("Hello", is_stream).await;
        assert_eq!(reply.answer()["status"], "failed");
        assert!(!reply.body.contains("provider failed"));
        assert_eq!(transport.bodies().len(), 1);
        assert!(reply.questions().is_empty());
        let session = sessions.get(&reply.id()).unwrap();
        assert!(pending(&session).is_empty());
    }
}

fn both() -> [Content; 2] {
    [question("apr_test"), question("other")]
}

#[tokio::test(start_paused = true)]
async fn test_provider_background_validates_approval_batch_before_publication() {
    let work = Work::new(Act::decide(|request| {
        ask_in(session(request), &both());
        say(AgentResponse::new(vec![crate::support::cites::assistant(
            vec![question("apr_test")],
        )]))
    }));
    let answer = work.run(json!({})).await;
    assert_eq!(answer["status"], "failed");
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("must emit every unqueued pending approval request"),
        "{message}"
    );
    assert_eq!(answer["output"], json!([]));
    assert!(work.sessions.get(ID).is_none());
}

/// The server is lost after the session has the call and before the answer has it.
#[tokio::test(start_paused = true)]
async fn test_provider_background_recovery_preserves_mcp_approval_request_id() {
    let native = "native-provider-approval";
    let call = content(json!({
        "type": "mcp_server_tool_call", "call_id": "provider-call", "tool_name": "delete_file",
        "server_name": "my_server", "arguments": "{\"path\": \"/foo\"}",
        "additional_properties": {"approval_request_id": native},
    }));
    let first = AgentResponse {
        messages: vec![
            crate::support::cites::assistant(vec![call]),
            Message::tool(vec![Content::function_result("provider-call", "ok")]),
        ],
        ..begun()
    };
    let work = Work::new(Act::decide(move |request| {
        let session = session(request);
        session.set_service_id(Some(json!("private-service-thread")));
        if request.input.iter().any(|it| it.text() == "ask") {
            ask_in(session, &[question(native)]);
            let asked = crate::support::cites::assistant(vec![question(native)]);
            let updates = crate::support::updates_of(vec![asked.clone()]);
            return crate::support::both(updates, AgentResponse::new(vec![asked]));
        }
        if is_first(request) {
            ask_in(session, &[]);
            return say(first.clone());
        }
        say(texts("done"))
    }));
    let asked = Caller::local(work.host()).say("ask", false).await;
    let id = asked.question();
    let more = json!({"previous_response_id": asked.id(), "input": [decide(&id, true)]});
    let (host, seen) = (work.host(), work.clone());
    let run = move || async move {
        let caller = Caller::local(host).with_header("x-agent-response-id", ID);
        start(&caller, more).await;
    };
    crash(run, move || {
        let state = seen.sessions.state(ID, WORK);
        state.is_some_and(|it| {
            it["outputs"]
                .as_array()
                .is_some_and(|parts| !parts.is_empty())
        })
    })
    .await;
    let answer = work.caller().until_done(ID).await;
    assert_done(&answer);
    let output = answer["output"].as_array().unwrap();
    let call = output
        .iter()
        .find(|item| item["type"] == "mcp_call")
        .unwrap();
    assert_eq!(call["approval_request_id"], id);
    assert!(!answer.to_string().contains(native));
    let state = work.sessions.state(ID, WORK).unwrap();
    assert!(state["outputs"][0].to_string().contains(native));
}
