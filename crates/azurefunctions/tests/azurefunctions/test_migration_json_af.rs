//! The JSON of an old state is the same one after its way through the host, and after a restart.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_azurefunctions::Configure;
use agent_framework_core::types::Message;
use agent_framework_durable::state::snapshot_digest;
use agent_framework_durable::{AddressVersion, DurableAgent};
use agent_framework_testkit::{FakeClient, ManualClock, say};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::model::Talk;

const ADDRESS: &str = "@dafx-json-agent@dest";
const PLACES: [&str; 2] = ["source", "completion"];

/// A new conversation that takes an old one.
struct Moving {
    talk: Talk,
    clock: ManualClock,
}

impl Moving {
    fn new() -> Self {
        let clock = ManualClock::new();
        let time = clock.clone();
        let configure: Configure = Arc::new(move |agent: DurableAgent| {
            agent
                .with_clock(Arc::new(time.clone()))
                .with_delivery_window(Duration::from_hours(1))
        });
        let client = FakeClient::new([say("unused")]);
        Self {
            talk: Talk::new(client, "json-agent", ADDRESS, AddressVersion::V1, configure),
            clock,
        }
    }

    async fn take(&mut self, order: &Value) -> Value {
        let result = self.talk.call("migrate", Some(order)).await.unwrap();
        let expected =
            json!({"status": "migrated", "migrationId": "migration-1", "sessionId": ADDRESS});
        assert_eq!(result, expected);
        assert_eq!(self.talk.client.calls(), 0);
        self.talk.state()
    }

    /// The same order changes nothing.
    async fn take_again(&mut self, order: &Value) {
        let saved = self.talk.saved.clone();
        self.take(order).await;
        assert_eq!(self.talk.saved, saved);
    }
}

fn digest(value: &Value) -> String {
    snapshot_digest(value.as_object().unwrap())
}

/// A value with, or without, names that have a meaning in the Python package of Azure Functions.
fn payload(is_marked: bool) -> Value {
    let mut value = json!({"keep": [null, false, 0, 0.0, "雪"]});
    if is_marked {
        value["__module__"] = "tests".into();
        value["__class__"] = "_BenignProbe".into();
        value["__data__"] = json!({"value": 7});
    }
    value
}

/// An old state without a conversation, and the only turn that is known.
fn old() -> (Value, Value) {
    let source = json!({"schemaVersion": "1.1.0", "data": {"conversationHistory": []}});
    let result = json!({
        "correlationId": "done",
        "outcome": "succeeded",
        "completedAt": "2024-01-03T04:05:06+00:00",
        "response": {"messages": [
            {"role": "assistant", "contents": [{"$type": "text", "text": "done"}]},
        ]},
    });
    (source, result)
}

fn order(source: &Value, result: &Value) -> Value {
    let id = digest(source);
    json!({
        "source": source,
        "sourceDigest": id,
        "sourceSessionId": "legacy-source",
        "destinationSessionId": ADDRESS,
        "migrationId": "migration-1",
        "ownershipTransferId": "transfer-1",
        "completionEvidence": {
            "sourceDigest": id, "evidenceId": "journal-1", "complete": true, "results": [result],
        },
    })
}

/// An order with a value that no program knows at this place.
fn order_with(value: &Value, place: &str) -> Value {
    let (mut source, mut result) = old();
    if place == "source" {
        source["futureRoot"] = value.clone();
    } else {
        result["futureResult"] = value.clone();
    }
    order(&source, &result)
}

/// The value of [`order_with`] in the new state.
fn kept<'a>(state: &'a Value, place: &str) -> &'a Value {
    if place == "source" {
        &state["futureRoot"]
    } else {
        &state["data"]["terminalResults"]["done"]["futureResult"]
    }
}

/// An order with this counter at one of the places where a program counts.
fn counted(place: &str, count: &Value) -> Value {
    let (mut source, mut result) = old();
    let time = "2024-01-01T00:00:00Z";
    let usage = json!({"totalTokenCount": count});
    match place {
        "source" => {
            source["data"]["truncation"] = json!({
                "evictedMessageCount": count, "firstEvictedAt": time, "lastEvictedAt": time,
            });
        }
        "source-position" => source["data"]["ingestedPositions"] = json!({"producer": count}),
        "source-usage" => {
            source["data"]["conversationHistory"] =
                json!([{"$type": "response", "correlationId": "done", "usage": usage}]);
        }
        "completion" => result["response"]["usage"] = usage,
        _ => {
            result["response"]["messages"][0]["contents"] =
                json!([{"$type": "usage", "usage": usage}]);
        }
    }
    let mut order = order(&source, &result);
    if place == "source-position" {
        let mut message = Message::user("accepted");
        message.message_id = Some("accepted".into());
        order["deliveryEvidence"] = json!({
            "sourceDigest": digest(&source), "evidenceId": "accepted-inputs", "complete": true,
            "messages": [message],
            "messagePositions": [{"producer": "producer", "position": 1}],
        });
    }
    order
}

fn counter<'a>(state: &'a Value, place: &str) -> &'a Value {
    let data = &state["data"];
    let response = &data["terminalResults"]["done"]["response"];
    match place {
        "source" => &data["truncation"]["evictedMessageCount"],
        "source-position" => &data["ingestedPositions"]["producer"],
        "source-usage" => &data["conversationHistory"][0]["usage"]["totalTokenCount"],
        "completion" => &response["usage"]["totalTokenCount"],
        _ => &response["messages"][0]["contents"][0]["usage"]["totalTokenCount"],
    }
}

fn time(value: &Value) -> DateTime<Utc> {
    value.as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn test_registered_migration_preserves_json_and_digest() {
    for is_marked in [false, true] {
        for place in PLACES {
            let value = payload(is_marked);
            let order = order_with(&value, place);
            let mut moving = Moving::new();

            let state = moving.take(&order).await;

            assert_eq!(kept(&state, place).to_string(), value.to_string());
            let binding = &state["data"]["migration"];
            assert_eq!(binding["requestDigest"], digest(&order));
            assert_eq!(binding["sourceDigest"], digest(&order["source"]));
            let expires = &state["data"]["terminalResults"]["done"]["resultExpiresAt"];
            let window = time(expires) - time(&binding["createdAt"]);
            assert_eq!(window, TimeDelta::hours(1));
            let mut result = order["completionEvidence"]["results"][0].clone();
            result["resultExpiresAt"] = expires.clone();
            assert_eq!(state["data"]["terminalResults"], json!({"done": result}));
            let receipt = json!({
                "correlationId": "done", "outcome": "succeeded",
                "completedAt": "2024-01-03T04:05:06+00:00",
                "resultExpiresAt": expires, "resultState": "available",
            });
            let receipts = json!({"done": receipt});
            assert_eq!(state["data"]["completionReceipts"], receipts);

            // The time for the answers does not start again.
            moving.clock.advance(Duration::from_mins(5));
            for _ in 0..2 {
                moving.take_again(&order).await;
            }
        }
    }
}

/// Counters with more digits than a float has are refused here, see `docs/differences.md`.
#[tokio::test]
async fn test_registered_migration_exact_counters() {
    for place in [
        "source",
        "source-position",
        "source-usage",
        "completion",
        "completion-content",
    ] {
        // The sender names the state by the digest of `1.0`, and writes the number in another way.
        let text = counted(place, &json!(1.0)).to_string();
        let written = |token: &str| -> Value {
            serde_json::from_str(&text.replace(":1.0", &format!(":{token}"))).unwrap()
        };
        let order = written("1e0");
        let mut moving = Moving::new();
        let state = moving.take(&order).await;
        assert_eq!(*counter(&state, place), 1.0, "{place}");
        moving.take_again(&order).await;

        for token in [
            "9223372036854775807.1",
            "9223372036854775808.0",
            "1.5",
            "-1.0",
        ] {
            let mut moving = Moving::new();
            moving.talk.refused("migrate", Some(&written(token))).await;
            assert_eq!(moving.talk.saved, None, "{place}: {token}");
        }
    }
}

#[tokio::test]
async fn test_registered_migration_opaque_numbers() {
    for place in PLACES {
        for token in ["1.00000000000000001", "1e-9999999999999999999"] {
            let number: Value = serde_json::from_str(token).unwrap();
            let value = json!({"usage": {"totalTokenCount": number}, "literal": token});

            let state = Moving::new().take(&order_with(&value, place)).await;

            assert_eq!(*kept(&state, place), value);
        }
    }
}

#[tokio::test]
async fn test_registered_migration_public_digest_and_float_retry() {
    let count = json!(1.000_000_000_000_000_1e18);
    for place in PLACES {
        let order = counted(place, &count);
        let mut moving = Moving::new();

        let state = moving.take(&order).await;

        let binding = &state["data"]["migration"];
        assert_eq!(binding["sourceDigest"], order["sourceDigest"]);
        assert_eq!(binding["requestDigest"], digest(&order));
        assert_eq!(counter(&state, place).to_string(), count.to_string());
        moving.take_again(&order).await;
    }
}

#[tokio::test]
async fn test_registered_cold_migration_reset_preserves_results() {
    for is_marked in [false, true] {
        let order = order_with(&payload(false), "completion");
        let mut moving = Moving::new();
        let mut state = moving.take(&order).await;
        state["data"]["terminalResults"]["done"]["futureResult"] = payload(is_marked);
        moving.talk.saved = Some(state.to_string());
        moving.clock.advance(Duration::from_mins(5));

        moving.talk.call("reset", None).await.unwrap();

        state["data"].as_object_mut().unwrap().remove("session");
        assert_eq!(moving.talk.state(), state);
        moving.take_again(&order).await;
    }
}
