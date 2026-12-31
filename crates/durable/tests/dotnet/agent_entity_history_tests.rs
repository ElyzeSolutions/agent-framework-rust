//! What the model gets from the saved conversation.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ContentKind, Message};
use agent_framework_durable::worker::StateWrite;
use agent_framework_durable::{AddressVersion, DurableAgent, HistoryMode};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::entity::{Entity, call};

fn entry(kind: &str, turn: &str, role: &str, contents: &Value) -> Value {
    json!({
        "$type": kind, "correlationId": turn, "createdAt": "2026-01-02T03:04:05+00:00",
        "messages": [{"role": role, "contents": contents}],
    })
}

fn text(text: &str) -> Value {
    json!([{"$type": "text", "text": text}])
}

fn state(version: &str, history: &Value) -> Value {
    let mut state = json!({"schemaVersion": version, "data": {"conversationHistory": history}});
    if version == "2.0.0" {
        state["data"]["terminalResults"] = json!({});
        state["data"]["completionReceipts"] = json!({});
    }
    state
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

fn last(model: &FakeClient) -> Vec<Message> {
    let requests = model.requests();
    requests
        .last()
        .unwrap()
        .messages
        .visible()
        .cloned()
        .collect()
}

#[tokio::test]
async fn agent_without_context_pipeline_does_not_replay_error_responses_async() {
    let history = json!([
        entry("request", "old", "user", &text("old request")),
        entry("response", "old", "assistant", &text("old response")),
        entry(
            "errorResponse",
            "failed",
            "assistant",
            &text("must not replay")
        ),
    ]);
    let model = FakeClient::new([say("response")]);
    let agent = ChatAgent::builder(model.clone()).name("agent").build();
    let agent = DurableAgent::new(Arc::new(agent.unwrap())).unwrap();
    let agent = agent.with_history(HistoryMode::Replay);
    let request = json!({"message": "new request", "correlationId": "new"});
    let state = state("2.0.0", &history).to_string();
    let reply = call(&agent, Some(state), "run", Some(request)).await;
    assert!(matches!(reply.unwrap().state, StateWrite::Replace(_)));
    assert_eq!(
        texts(&last(&model)),
        ["old request", "old response", "new request"]
    );
}

#[tokio::test]
async fn entity_preserves_but_does_not_create_compaction_entries_async() {
    let mut summary = entry("compaction", "", "assistant", &text("shared summary"));
    summary.as_object_mut().unwrap().remove("correlationId");
    let mut entity = Entity::new(Some(state("2.0.0", &json!([summary]))));
    entity.run("new", 1).await;
    assert_eq!(texts(&last(&entity.model)), ["shared summary", "request"]);
    let history = entity.data()["conversationHistory"].as_array().unwrap();
    let kinds: Vec<_> = history.iter().map(|entry| &entry["$type"]).collect();
    assert_eq!(kinds, ["compaction", "request", "response"]);
    assert_eq!(
        history[0]["messages"][0]["contents"],
        text("shared summary")
    );
}

/// A conversation of the first version goes on in the second one.
#[tokio::test]
async fn legacy_migration_uses_provider_replay_without_duplicating_current_request_async() {
    let history = json!([
        entry("request", "old", "user", &text("old request")),
        entry("response", "old", "assistant", &text("old response")),
        entry(
            "errorResponse",
            "failed",
            "assistant",
            &text("must not replay")
        ),
        entry(
            "response",
            "reasoning",
            "assistant",
            &json!([
                {"$type": "reasoning", "text": "private reasoning"}, {"$type": "text", "text": "visible answer"},
            ])
        ),
    ]);
    let mut entity = Entity::new(Some(state("1.1.0", &history)));
    let agent = entity.agent.clone().with_version(AddressVersion::V2);
    entity.agent = agent.with_old_sessions();
    entity.run("new-1", 1).await;
    let sent = last(&entity.model);
    let mut expected = vec!["old request", "old response", "visible answer", "request"];
    assert_eq!(texts(&sent), expected);
    let contents = sent.iter().flat_map(|message| &message.contents);
    let mut kinds = contents.map(|content| &content.kind);
    assert!(!kinds.any(|kind| matches!(kind, ContentKind::Reasoning(_))));
    let history = entity.data()["conversationHistory"].as_array().unwrap();
    let own = history
        .iter()
        .filter(|entry| entry["correlationId"] == "new-1");
    assert_eq!(own.count(), 2);

    entity.run("new-2", 1).await;
    expected.extend(["response", "request"]);
    assert_eq!(texts(&last(&entity.model)), expected);
}

mod draft_sample_profile_telemetry_tests {
    use agent_framework_core::telemetry::metrics::retention::OPERATIONS;
    use agent_framework_durable::{Retention, StateBudget};
    use agent_framework_testkit::Recorder;
    use serde_json::{Value, json};

    use super::{last, texts};
    use crate::entity::Entity;

    #[tokio::test]
    async fn draft_sample_profile_evicts_transcript_but_preserves_completion_and_idempotency_async()
    {
        let recorder = Recorder::start();
        let mut entity = Entity::new(None);
        entity.agent = entity
            .agent
            .clone()
            .with_retention(Retention::new().with_budget(StateBudget::Bytes(12_000)))
            .with_telemetry(recorder.telemetry(&[]).unwrap());
        let first = json!({"correlationId": "first", "messages": [
            {"role": "user", "contents": [{"type": "text", "text": format!("FIRST-MARKER {}", "a".repeat(1_500))}]},
            {"role": "assistant", "contents": [
                {"type": "function_call", "call_id": "connected", "name": "remember_note", "arguments": "{}"},
            ]},
            {"role": "tool", "contents": [
                {"type": "function_result", "call_id": "connected", "result": "stored"},
            ]},
        ]});
        entity.call("run", Some(first)).await.unwrap();
        assert_eq!(recorder.measured(&OPERATIONS).len(), 1);
        for turn in 2..9 {
            let id = format!("turn-{turn}");
            let request =
                json!({"message": format!("{id} {}", "b".repeat(1_500)), "correlationId": id});
            entity.call("run", Some(request)).await.unwrap();
            assert_eq!(recorder.measured(&OPERATIONS).len(), turn);
        }
        let data = entity.data();
        let history = data["conversationHistory"].to_string();
        assert!(!history.contains("FIRST-MARKER") && !history.contains("connected"));
        assert!(history.contains("turn-8"));
        assert_ne!(data["truncation"], Value::Null);
        assert!(entity.answers().contains(&"first"));
        assert_eq!(entity.receipt("first")["resultState"], "available");

        let calls = entity.model.calls();
        let saved = entity.state.clone();
        let again = entity.try_run("first").await.unwrap().unwrap();
        assert!(again.to_string().contains("response"));
        assert_eq!((entity.model.calls(), &entity.state), (calls, &saved));
        entity.try_run("diagnostic").await.unwrap();
        let sent = texts(&last(&entity.model));
        assert!(sent.iter().all(|text| !text.contains("FIRST-MARKER")));
    }
}
