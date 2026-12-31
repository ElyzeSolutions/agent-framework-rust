use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, JsonMap, Message};
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_hosting_openai::conversations::{Conversation, ConversationStore as _};
use agent_framework_hosting_openai::responses::{ResponseReader, ResponsesReply, ResponsesServer};
use agent_framework_testkit::{Act, ScriptedAgent, in_time, text_updates};
use futures_util::StreamExt as _;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use crate::server::{id, kinds, of};
use crate::slow_store::SlowStore;

fn body(value: &Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

fn ana() -> Owner {
    Owner::new("ana").unwrap()
}

async fn open(server: &ResponsesServer, request: Value) -> ResponseReader {
    match server.create(&ana(), &body(&request)).await.unwrap() {
        ResponsesReply::Events(events) => events,
        other => panic!("{other:?}"),
    }
}

async fn next(reader: &mut ResponseReader) -> Option<Value> {
    let event = in_time(reader.next()).await?;
    Some(event.data().clone())
}

async fn rest(reader: &mut ResponseReader) -> Vec<Value> {
    let mut events = Vec::new();
    while let Some(event) = next(reader).await {
        events.push(event);
    }
    events
}

/// Reads up to the first event of this kind.
async fn until(reader: &mut ResponseReader, kind: &str) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let event = next(reader).await.unwrap();
        let is_last = event["type"] == kind;
        events.push(event);
        if is_last {
            return events;
        }
    }
}

/// An agent that writes a part of its text, waits for the gate, and ends then in this way.
fn gated(outcome: &str) -> (ResponsesServer, Arc<Semaphore>) {
    let gate = Arc::new(Semaphore::new(0));
    let end = match outcome {
        "failed" => Act::Break(Vec::new(), Error::new(ErrorKind::Agent, "a secret reason")),
        _ => Act::Say(Box::new(AgentResponse::new(vec![Message::assistant(
            "Hello",
        )]))),
    };
    let begin = text_updates("msg-1", &["Hello"]);
    let agent = ScriptedAgent::new(Act::Gate(begin, Arc::clone(&gate), Box::new(end)));
    (ResponsesServer::new(AgentState::new(agent)), gate)
}

const BACKGROUND: [&str; 3] = ["completed", "failed", "cancelled"];

#[tokio::test]
async fn synthesized_terminal_event_is_published_with_response_async() {
    for outcome in BACKGROUND {
        let (server, gate) = gated(outcome);
        let mut reader = open(
            &server,
            json!({"input": "Hi", "background": true, "stream": true}),
        )
        .await;
        let begun = until(&mut reader, "response.output_text.delta").await;
        let id = id(&begun[0]["response"]);
        if outcome == "cancelled" {
            server.cancel(&ana(), &id).await.unwrap();
        } else {
            gate.add_permits(1);
        }

        let mut last = Value::Null;
        while let Some(event) = next(&mut reader).await {
            if event.get("response").is_some() {
                // Who sees the end can read the same answer at once.
                assert_eq!(server.get(&ana(), &id).unwrap(), event["response"]);
            }
            last = event;
        }
        assert_eq!(last["type"], format!("response.{outcome}"));
        assert_eq!(last["response"]["status"], outcome);
    }
}

#[tokio::test]
async fn synthesized_terminal_event_preserves_output_for_readers_and_replay_async() {
    for outcome in BACKGROUND {
        let (server, gate) = gated(outcome);
        let mut first = open(
            &server,
            json!({"input": "Hi", "background": true, "stream": true}),
        )
        .await;
        let mut seen = until(&mut first, "response.output_text.delta").await;
        let id = id(&seen[0]["response"]);
        let mut second = server.read_again(&ana(), &id, None).unwrap();
        assert_eq!(until(&mut second, "response.output_text.delta").await, seen);

        if outcome == "cancelled" {
            let cancelled = in_time(server.cancel(&ana(), &id)).await.unwrap();
            assert_eq!(cancelled["status"], "cancelled");
        } else {
            gate.add_permits(1);
        }
        let end = rest(&mut first).await;
        assert_eq!(rest(&mut second).await, end);
        let last = end.last().unwrap();
        assert_eq!(last["type"], format!("response.{outcome}"));
        assert_eq!(last["response"]["output"][0]["content"][0]["text"], "Hello");
        if outcome == "failed" {
            let error = last["response"]["error"].to_string();
            assert!(
                !error.contains("secret") && error.contains("server_error"),
                "{error}"
            );
        }

        let number = seen.last().unwrap()["sequence_number"].as_u64();
        seen.extend(end.clone());
        let mut again = server.read_again(&ana(), &id, None).unwrap();
        assert_eq!(rest(&mut again).await, seen);
        let mut resumed = server.read_again(&ana(), &id, number).unwrap();
        assert_eq!(rest(&mut resumed).await, end);
        // An answer that ended cannot be cancelled.
        assert_eq!(server.cancel(&ana(), &id).await.unwrap_err().status, 400);
    }
}

/// In .NET this is so for each stream. In Rust a caller who waits for an answer without `background` stops the run when they leave.
#[tokio::test]
async fn create_response_streaming_async_cancelled_reader_does_not_cancel_producer_or_other_reader_async()
 {
    let (server, gate) = gated("completed");
    let mut reader = open(
        &server,
        json!({"input": "Hi", "background": true, "stream": true}),
    )
    .await;
    let id = id(&next(&mut reader).await.unwrap()["response"]);
    let mut other = server.read_again(&ana(), &id, None).unwrap();
    drop(reader);
    gate.add_permits(1);

    let events = rest(&mut other).await;
    assert_eq!(kinds(&events).last(), Some(&"response.completed"));
    let mut again = server.read_again(&ana(), &id, None).unwrap();
    assert_eq!(rest(&mut again).await, events);
}

#[tokio::test]
async fn executor_terminal_event_is_preserved_without_synthesized_completion_async() {
    for (reason, kind) in [
        ("stop", "response.completed"),
        ("length", "response.incomplete"),
    ] {
        let mut answer = AgentResponse::new(vec![Message::assistant("Hello")]);
        answer.finish_reason = Some(reason.into());
        let agent = ScriptedAgent::new(Act::Say(Box::new(answer)));
        let server = ResponsesServer::new(AgentState::new(agent));
        let mut reader = open(
            &server,
            json!({"input": "Hi", "background": true, "stream": true}),
        )
        .await;
        let events = rest(&mut reader).await;
        let ends = events.iter().filter(|event| {
            ["response.completed", "response.incomplete"].contains(&event["type"].as_str().unwrap())
        });
        assert_eq!(ends.count(), 1);
        let last = events.last().unwrap();
        assert_eq!(last["type"], kind);
        let id = id(&last["response"]);
        assert_eq!(server.get(&ana(), &id).unwrap(), last["response"]);
    }
}

#[tokio::test]
async fn create_response_streaming_async_waits_for_conversation_write_before_publishing_completion_async()
 {
    for fails in [false, true] {
        let store = Arc::new(SlowStore::new(fails));
        let talk = Conversation {
            id: "conv_test".to_owned(),
            created_at: 1,
            metadata: JsonMap::new(),
        };
        store.create(&ana(), &talk).await.unwrap();
        let server = ResponsesServer::new(AgentState::new(ScriptedAgent::streaming(&["Hello"])))
            .conversations(Arc::clone(&store) as _);
        let request =
            json!({"input": "Hi", "conversation": "conv_test", "background": true, "stream": true});
        let mut reader = open(&server, request).await;
        let begun = until(&mut reader, "response.output_text.delta").await;
        let id = id(&begun[0]["response"]);

        in_time(store.began.acquire()).await.unwrap().forget();
        assert_eq!(server.get(&ana(), &id).unwrap()["status"], "in_progress");
        store.gate.add_permits(1);
        let events = rest(&mut reader).await;
        let last = events.last().unwrap();
        if fails {
            assert_eq!(last["type"], "response.failed");
            assert!(!last.to_string().contains("disk"));
            // The text that the caller saw stays.
            assert_eq!(last["response"]["output"][0]["content"][0]["text"], "Hello");
        } else {
            assert_eq!(last["type"], "response.completed");
            assert_eq!(of(&events, "response.output_item.done").len(), 1);
        }
    }
}
