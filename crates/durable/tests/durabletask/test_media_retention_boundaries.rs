//! Pictures, files and large results of tools: they stay exactly as they are, or they go as a whole.

use std::collections::HashSet;

use agent_framework_agent::SessionHistory;
use agent_framework_compaction::CompactionProvider;
use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_core::{BoxFuture, CompactionStrategy, History, transcript::MessageList};
use agent_framework_durable::retention::StateCapacityError;
use agent_framework_durable::state::message_identity;
use agent_framework_durable::{DurableAgent, Retention, RetentionMode, StateBudget};
use agent_framework_testkit::{FakeClient, say};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::history::{plain, rows};
use crate::host::{Host, chat};
use crate::service::{builder, durable};
use crate::state::map;

const CASES: [&str; 6] = [
    "inline-png",
    "inline-text",
    "uri-image",
    "hosted-file",
    "mixed-tool",
    "large-tool",
];

/// Bytes that no compression makes smaller.
fn noise() -> String {
    let mut bytes = Vec::new();
    for number in 0_u32..96 {
        bytes.extend(Sha256::digest(number.to_be_bytes()));
    }
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}

/// A question, a call with a thought, and the result.
fn payload(kind: &str, turn: &str) -> Vec<Value> {
    let own = json!({"type": "text", "nested": {"type": "error", "labels": [turn, "界", 0, false, null]}});
    let text = "inline document 界\n".repeat(400);
    let text = format!("data:text/plain;base64,{}", STANDARD.encode(text));
    let media = match kind {
        "inline-png" => json!({"type": "data", "uri": noise(), "media_type": "image/png"}),
        "inline-text" => json!({"type": "data", "uri": text, "media_type": "text/plain"}),
        "uri-image" => {
            json!({"type": "uri", "uri": "https://example.test/image.png?version=1", "media_type": "image/png"})
        }
        "hosted-file" => {
            json!({"type": "hosted_file", "file_id": format!("file-{turn}"), "additional_properties": own})
        }
        _ => json!({"type": "text", "text": "Use the tool payload"}),
    };
    let call = format!("{turn}-call");
    let large = "界🚀".repeat(700);
    let arguments = if kind == "large-tool" {
        // The text stays as it is, with its spaces.
        json!(format!("{{\n  \"query\": \"{large}\"\n}}"))
    } else {
        json!({"query": turn, "metadata": own})
    };
    let mut result =
        json!({"type": "function_result", "call_id": call, "additional_properties": own});
    match kind {
        "mixed-tool" => {
            result["items"] = json!([
                {"type": "text", "text": "tool text 界", "additional_properties": own},
                {"type": "data", "uri": noise(), "media_type": "image/png"},
            ]);
        }
        "large-tool" => result["result"] = json!({"records": [large], "metadata": own}),
        _ => result["result"] = json!({"records": [turn], "metadata": own}),
    }
    let question = format!("{turn}: {}", "context ".repeat(400));
    vec![
        json!({
            "type": "message", "role": "user", "message_id": format!("{turn}-input"),
            "author_name": "media-user", "additional_properties": own,
            "contents": [{"type": "text", "text": question}, media],
        }),
        json!({
            "type": "message", "role": "assistant", "message_id": format!("{turn}-call-message"),
            "author_name": "planner", "additional_properties": own,
            "contents": [
                {"type": "text_reasoning", "id": format!("{turn}-reasoning"), "text": "Keep this thought",
                    "protected_data": format!("opaque-{turn}"), "additional_properties": own},
                {"type": "function_call", "call_id": call, "name": "lookup", "arguments": arguments},
            ],
        }),
        json!({
            "type": "message", "role": "tool", "message_id": format!("{turn}-result-message"),
            "author_name": "lookup", "additional_properties": own, "contents": [result],
        }),
    ]
}

fn request(turn: &str, messages: &[Value]) -> Value {
    json!({"message": "media", "correlationId": turn, "contextMessages": messages})
}

/// The answers of the model, each one with an id.
fn client(first: usize, count: usize) -> FakeClient {
    FakeClient::new((first..first + count).map(|number| {
        let mut answer = say(format!("answer-{number}"));
        answer.messages[0].message_id = Some(format!("answer-{number}"));
        answer
    }))
}

/// Hides the messages with these ids.
struct Hide(HashSet<String>);

impl CompactionStrategy for Hide {
    fn name(&self) -> &'static str {
        "hide"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        for entry in messages.entries_mut() {
            let id = entry.message.message_id.as_ref();
            if id.is_some_and(|id| self.0.contains(id)) {
                entry.marks.exclude("test");
            }
        }
        Box::pin(std::future::ready(Ok(true)))
    }
}

/// The message without the marks of compaction.
fn clean(message: &Message) -> Value {
    let mut message = plain(message.clone());
    let own = &mut message.additional_properties;
    own.retain(|key, _| {
        !matches!(
            key.as_str(),
            "_excluded" | "_exclude_reason" | "_group" | "_attribution"
        )
    });
    json!(message)
}

fn ids(host: &Host) -> Vec<String> {
    let rows = rows(&host.state());
    let id = |row: &Value| row["messageId"].as_str().unwrap().to_owned();
    rows.iter().map(id).collect()
}

fn receipts(host: &Host) -> JsonMap {
    map(host.raw()["data"]["pythonIngestion"]["messages"].clone())
}

#[tokio::test]
async fn test_media_payloads_survive_policy_matrix_json_reload_and_next_model_call() {
    for kind in CASES {
        let mut seed = Host::new(chat(&client(1, 8)));
        for turn in 0..8 {
            let turn = format!("seed-{turn}");
            seed.run(request(&turn, &payload(kind, &turn))).await;
        }
        let seed_state = seed.raw();
        for flags in 0..4 {
            let (follows, is_tight) = (flags & 1 > 0, flags & 2 > 0);
            check(kind, &seed_state, follows, is_tight).await;
        }
    }
}

async fn check(kind: &str, seed: &Value, follows: bool, is_tight: bool) {
    let size = |state: &Value| state.to_string().len() as u64;
    let budget = size(seed) * 8 / 10;
    let hidden = [
        "seed-0-input",
        "seed-0-call-message",
        "seed-0-result-message",
    ];
    let hidden = hidden
        .into_iter()
        .chain(["answer-1", "seed-1-call-message"]);
    let hidden: HashSet<String> = hidden.map(str::to_owned).collect();
    let mode = if follows {
        RetentionMode::FollowCompaction
    } else {
        RetentionMode::KeepAll
    };
    let rules = Retention::new().with_mode(mode).with_budget(if is_tight {
        StateBudget::Bytes(budget)
    } else {
        StateBudget::Off
    });
    let compaction = CompactionProvider::new().with_after(std::sync::Arc::new(Hide(hidden)));
    let agent = builder(&client(9, 1))
        .provider(compaction)
        .provider(History::new(SessionHistory::new().skip_excluded()));
    let mut host = Host::new(durable(agent).with_retention(rules)).with_state(seed);
    let before = ids(&host);
    let current = payload(kind, "current");
    let answer = host.run(request("current", &current)).await;
    assert_eq!(answer.text(), "answer-9");

    let left = ids(&host);
    let newest = [
        "current-input",
        "current-call-message",
        "current-result-message",
        "answer-9",
    ];
    assert_eq!(
        left[left.len() - 4..],
        newest,
        "{kind} {follows} {is_tight}"
    );
    let has = |id: &str| left.iter().any(|known| known == id);
    for turn in 0..8 {
        let (call, result) = (
            format!("seed-{turn}-call-message"),
            format!("seed-{turn}-result-message"),
        );
        assert_eq!(has(&call), has(&result), "half of a call: {kind} {turn}");
    }
    let removed = before.len() + 4 - left.len();
    if is_tight {
        assert!(removed > 4);
        assert!(size(&host.raw()) * 100 < budget * 85);
    } else if follows {
        assert_eq!(removed, 4);
        assert!(!has("seed-0-input") && !has("answer-1") && has("seed-1-call-message"));
    } else {
        assert_eq!(removed, 0);
    }
    let count = host.raw()["data"]["truncation"]["evictedMessageCount"].as_u64();
    assert_eq!(count.unwrap_or(0), removed as u64);

    // Every message that is left has all of its parts, also the reasoning that the model does not get again.
    let state = host.state();
    let entries = state.entries();
    let messages: Vec<_> = entries.flat_map(|one| one.messages().unwrap()).collect();
    for original in &current {
        let id = original["message_id"].as_str();
        let saved = messages.iter().find(|one| one.message_id.as_deref() == id);
        let original: Message = serde_json::from_value(original.clone()).unwrap();
        assert_eq!(clean(saved.unwrap()), clean(&original), "{kind}");
    }

    // After a restart: an old turn gives its answer, an old message does not come back, and the model gets what is left.
    let next_client = client(10, 1);
    let agent: DurableAgent = durable(
        builder(&next_client).provider(History::new(SessionHistory::new().skip_excluded())),
    );
    let mut cold = Host::new(agent.with_retention(rules)).with_state(&host.raw());
    let again = cold.run(request("current", &current)).await;
    assert_eq!(json!(again), json!(answer));
    assert_eq!((cold.writes, next_client.calls()), (0, 0));
    let next = json!(Message::user("next model call").with_id("next-input"));
    let mut inputs = payload(kind, "seed-0");
    inputs.push(next.clone());
    let known = receipts(&cold);
    cold.run(request("next", &inputs)).await;
    let requests = next_client.requests();
    let sent = requests[0].messages.visible();
    let sent: Vec<_> = sent.filter_map(|one| one.message_id.clone()).collect();
    assert_eq!(sent.last().map(String::as_str), Some("next-input"));
    assert!(sent.contains(&"current-input".to_owned()));
    assert!(!sent.contains(&"seed-0-input".to_owned()));
    let mut expected = known;
    let next: Message = serde_json::from_value(next).unwrap();
    let identity = message_identity(&next).unwrap();
    expected.insert("next-input".to_owned(), json!([identity]));
    assert_eq!(receipts(&cold), expected);
    let gone = before.iter().filter(|id| !has(id));
    let after = ids(&cold);
    assert!(gone.into_iter().all(|id| !after.contains(id)));
}

#[tokio::test]
async fn test_newest_media_floor_cannot_be_deleted_to_make_a_commit_fit() {
    for kind in CASES {
        let request = request("protected", &payload(kind, "protected"));
        let mut probe = Host::new(chat(&client(1, 1)));
        probe.run(request.clone()).await;
        let budget = probe.raw().to_string().len() as u64 * 8 / 10;
        let model = client(1, 1);
        let rules = Retention::new().with_budget(StateBudget::Bytes(budget));
        let mut host = Host::new(chat(&model).with_retention(rules));
        let error = host.refuse(request).await;
        let error = StateCapacityError::of(&error).unwrap();
        assert!(error.floor * 100 >= budget * 85);
        assert_eq!((model.calls(), host.writes), (1, 0));
    }
}
