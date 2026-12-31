//! Port of `test_native_migration_json.py`: the JSON of an old state is the same one after the move, and after a restart.
//!
//! Python also takes a counter such as `9223372036854775807.0` digit by digit. JSON in Rust reads it as a float, so there the digest
//! of the sender does not match and the move is refused, see `docs/differences.md`.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Message;
use agent_framework_durable::state::snapshot_digest;
use agent_framework_testkit::{FakeClient, ManualClock, say};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use crate::host::{Host, chat};
use crate::migration::{digest, inputs, turns};
use crate::moved::{EMPTY, migrated, nothing, order};
use crate::state::map;

/// Python's SDK makes an object of its own from a JSON object with this name.
const MARKER: &str = "__durabletask_autoobject__";

const PLACES: [&str; 2] = ["source", "completion"];

struct Moving {
    host: Host,
    client: FakeClient,
    clock: ManualClock,
}

impl Moving {
    fn new() -> Self {
        let clock = ManualClock::new();
        let client = FakeClient::new([say("unused")]);
        let agent = chat(&client)
            .with_clock(Arc::new(clock.clone()))
            .with_delivery_window(Duration::from_hours(1));
        Self {
            host: Host::of(agent, "dest-session"),
            client,
            clock,
        }
    }

    async fn take(&mut self, order: &Value) {
        let result = self.host.call("migrate", Some(order.clone())).await;
        assert_eq!(result.unwrap(), Some(migrated()));
        assert_eq!(self.client.calls(), 0);
    }

    async fn take_again(&mut self, order: &Value) {
        let (saved, writes) = (self.host.saved.clone(), self.host.writes);
        self.take(order).await;
        assert_eq!((&self.host.saved, self.host.writes), (&saved, writes));
    }
}

fn payload(marker: Option<bool>) -> Value {
    let mut value = json!({"keep": [null, false, 0, 0.0, "雪"]});
    if let Some(marker) = marker {
        value[MARKER] = marker.into();
    }
    value
}

fn result() -> Value {
    json!({
        "correlationId": "done",
        "outcome": "succeeded",
        "completedAt": "2024-01-03T04:05:06+00:00",
        "response": {"messages": [
            {"role": "assistant", "contents": [{"$type": "text", "text": "done"}]},
        ]},
    })
}

/// An order with a value that no program knows at this place.
fn order_with(value: &Value, place: &str) -> Value {
    let (mut source, mut result) = (nothing(), result());
    if place == "source" {
        source["futureRoot"] = value.clone();
    } else {
        result["futureResult"] = value.clone();
    }
    signed(&source, &result)
}

fn signed(source: &Value, result: &Value) -> Value {
    let mut order = order(source);
    order["completionEvidence"] = turns(source, std::slice::from_ref(result));
    order
}

/// The value of [`order_with`] in the new state.
fn kept(state: &Value, place: &str) -> Value {
    if place == "source" {
        state["futureRoot"].clone()
    } else {
        state["data"]["terminalResults"]["done"]["futureResult"].clone()
    }
}

#[tokio::test]
async fn test_native_migration_preserves_json_and_digest() {
    for marker in [None, Some(false), Some(true)] {
        for place in PLACES {
            let value = payload(marker);
            let order = order_with(&value, place);
            let mut moving = Moving::new();
            moving.take(&order).await;
            assert_eq!(moving.host.writes, 1);
            let state = moving.host.raw();
            assert_eq!(kept(&state, place).to_string(), value.to_string());
            let binding = &state["data"]["migration"];
            assert_eq!(binding["requestDigest"], digest(&order));
            assert_eq!(binding["sourceDigest"], digest(&order["source"]));

            let time = |value: &Value| value.as_str().unwrap().parse::<DateTime<Utc>>().unwrap();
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
            assert_eq!(
                state["data"]["completionReceipts"],
                json!({"done": receipt})
            );

            // The time for the answers does not start again.
            moving.clock.advance(Duration::from_mins(5));
            for _ in 0..2 {
                moving.take_again(&order).await;
            }
        }
    }
}

/// An order with this counter at one of the places where a program counts.
fn counted(place: &str, count: &Value) -> Value {
    let (mut source, mut result) = (nothing(), result());
    let time = "2024-01-01T00:00:00Z";
    match place {
        "source" => {
            source["data"]["truncation"] = json!({
                "evictedMessageCount": count, "firstEvictedAt": time, "lastEvictedAt": time,
            });
        }
        "source-position" => source["data"]["ingestedPositions"] = json!({"producer": count}),
        "source-usage" => {
            source["data"]["conversationHistory"] = json!([
                {"$type": "response", "correlationId": "done", "usage": {"totalTokenCount": count}},
            ]);
        }
        "completion" => result["response"]["usage"] = json!({"totalTokenCount": count}),
        _ => {
            result["response"]["messages"][0]["contents"] =
                json!([{"$type": "usage", "usage": {"totalTokenCount": count}}]);
        }
    }
    let mut order = signed(&source, &result);
    if place == "source-position" {
        let mut message = Message::user("accepted");
        message.message_id = Some("accepted".into());
        let places = json!([{"producer": "producer", "position": 1}]);
        order["deliveryEvidence"] = inputs(&source, &[message], Some(places));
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

#[tokio::test]
async fn test_native_migration_exact_counters() {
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
            let text = text.replace(":1.0", &format!(":{token}"));
            serde_json::from_str(&text).unwrap()
        };
        let order = written("1e0");
        let mut moving = Moving::new();
        moving.take(&order).await;
        assert_eq!(*counter(&moving.host.raw(), place), 1.0, "{place}");
        moving.take_again(&order).await;

        for token in [
            "9223372036854775807.1",
            "9223372036854775808.0",
            "1.5",
            "-1.0",
            "true",
        ] {
            let mut moving = Moving::new();
            let order = written(token);
            let result = moving.host.call("migrate", Some(order)).await;
            assert!(result.is_err(), "{place}: {token}");
            assert_eq!(moving.host.saved, None);
        }
    }
}

#[tokio::test]
async fn test_native_migration_opaque_numbers() {
    for place in PLACES {
        for token in ["1.00000000000000001", "1e-9999999999999999999"] {
            let number: Value = serde_json::from_str(token).unwrap();
            let value = json!({"usage": {"totalTokenCount": number}, "literal": token});
            let text = order_with(&value, place).to_string();
            let text = text.replace(
                &format!("\"totalTokenCount\":{number}"),
                &format!("\"totalTokenCount\":{token}"),
            );
            assert!(text.contains(&format!(":{token}")));
            let mut moving = Moving::new();
            moving.take(&serde_json::from_str(&text).unwrap()).await;
            assert_eq!(kept(&moving.host.raw(), place), value);
        }
    }
}

#[tokio::test]
async fn test_native_migration_public_digest_and_float_retry() {
    let count = json!(1.000_000_000_000_000_1e18);
    for place in PLACES {
        let order = counted(place, &count);
        assert_ne!(
            snapshot_digest(&map(json!({"n": count}))),
            digest(&json!({"n": 0}))
        );
        let mut moving = Moving::new();
        moving.take(&order).await;
        let state = moving.host.raw();
        let binding = &state["data"]["migration"];
        assert_eq!(binding["sourceDigest"], order["sourceDigest"]);
        assert_eq!(binding["requestDigest"], digest(&order));
        assert_eq!(counter(&state, place).to_string(), count.to_string());
        moving.take_again(&order).await;
    }
}

#[tokio::test]
async fn test_native_cold_migration_reset_preserves_results() {
    for marker in [None, Some(false), Some(true)] {
        let order = order_with(&payload(None), "completion");
        let mut moving = Moving::new();
        moving.take(&order).await;
        let mut state = moving.host.raw();
        state["data"]["terminalResults"]["done"]["futureResult"] = payload(marker);
        moving.host.saved = Some(state.to_string());
        moving.clock.advance(Duration::from_mins(5));
        moving.host.reset().await;
        state["data"].as_object_mut().unwrap().remove("session");
        assert_eq!(moving.host.raw(), state);
        assert_eq!(moving.host.writes, 2);
        moving.take_again(&order).await;
    }
}

#[tokio::test]
async fn test_native_migration_retry_compares_original_json() {
    let order = order_with(&payload(Some(false)), "completion");
    let changes: [fn(&mut Value); 3] = [
        |value| drop(value.as_object_mut().unwrap().remove(MARKER)),
        |value| value[MARKER] = json!(0),
        |value| value["keep"] = json!(["different"]),
    ];
    for change in changes {
        let mut moving = Moving::new();
        moving.take(&order).await;
        let saved = moving.host.saved.clone();
        let mut changed = order.clone();
        change(&mut changed["completionEvidence"]["results"][0]["futureResult"]);
        assert_ne!(digest(&changed), digest(&order));
        let error = moving
            .host
            .call("migrate", Some(changed))
            .await
            .unwrap_err();
        assert!(error.to_string().contains(EMPTY), "{error}");
        assert_eq!((&moving.host.saved, moving.host.writes), (&saved, 1));
    }
}
