//! Removing old messages does not change what a caller gets for an old turn.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Clock;
use agent_framework_durable::{Retention, RetentionMode, SessionState, StateBudget};
use agent_framework_testkit::{FakeClient, ManualClock, say};
use chrono::TimeDelta;
use serde_json::{Value, json};

use crate::host::{Host, chat};
use crate::retention::{edit, ids, now, old, text};
use crate::service::codes;

const MODES: [RetentionMode; 2] = [RetentionMode::KeepAll, RetentionMode::FollowCompaction];

#[tokio::test]
async fn test_real_turn_retention_and_cold_duplicate_delivery() {
    for mode in MODES {
        for (window, age) in [
            (5, 1),
            (5, 4),
            (5, 5),
            (5, 30),
            (300, 1),
            (300, 30),
            (300, 61),
            (300, 299),
            (300, 300),
        ] {
            let clock = ManualClock::new();
            let client = FakeClient::new(["reply-1", "reply-2"].map(say));
            let agent = |budget| {
                let rules = Retention::new().with_mode(mode).with_budget(budget);
                chat(&client)
                    .with_retention(rules)
                    .with_delivery_window(Duration::from_secs(window))
                    .with_clock(Arc::new(clock.clone()))
            };
            let mut host = Host::new(agent(StateBudget::Off));
            let first = json!(host.say("original question", "old").await);
            // The conversation gets large, and its copy of the answer another text.
            let mut before = host.raw();
            for entry in before["data"]["conversationHistory"]
                .as_array_mut()
                .unwrap()
            {
                let message = &mut entry["messages"][0];
                message["contents"][0]["text"] = json!("transcript-only-copy");
                message["extensionData"] = json!({"auditPadding": "x".repeat(16_000)});
                if mode == RetentionMode::FollowCompaction {
                    message["extensionData"]["_excluded"] = json!(true);
                }
            }
            clock.advance(Duration::from_secs(age));
            let is_over = age >= window;
            let is_small = mode == RetentionMode::KeepAll;
            let budget = if is_small {
                StateBudget::Bytes(10_000)
            } else {
                StateBudget::Off
            };
            let mut host = Host::new(agent(budget)).with_state(&before);
            let receipt = before["data"]["completionReceipts"]["old"].clone();
            for turn in 0..2 {
                let writes = host.writes;
                let again = host.say("must not execute this new input", "old").await;
                if is_over {
                    assert_eq!(codes(&again), ["response_expired"]);
                    assert_eq!(again.additional_properties["durable_outcome"], "succeeded");
                } else {
                    assert_eq!(json!(again), first);
                }
                assert_eq!((host.writes, client.calls()), (writes, 1 + turn));
                if turn == 0 {
                    let new = host.say("new question", "new").await;
                    assert_eq!((new.text().as_str(), host.writes), ("reply-2", 1));
                }
            }
            let state = host.state();
            assert_eq!(state.message_count(), 2, "{mode:?} {window} {age}");
            let turns: Vec<_> = state
                .entries()
                .filter(|entry| entry.stored_messages().count() > 0)
                .map(|entry| entry.correlation_id().unwrap().to_owned())
                .collect();
            assert_eq!(turns, ["new", "new"]);
            let data = &host.raw()["data"];
            assert_eq!(data["truncation"]["evictedMessageCount"], 2);
            let mut expected = receipt;
            if is_over {
                expected["resultState"] = json!("unavailable");
                let at = chrono::DateTime::<chrono::Utc>::from(clock.wall());
                let at = at.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, false);
                expected["resultUnavailableAt"] = json!(at);
            }
            assert_eq!(data["completionReceipts"]["old"], expected);
            assert_eq!(data["terminalResults"].get("old").is_none(), is_over);
        }
    }
}

/// Messages without a proof of their turn promise nothing. Under pressure, a turn of the last minute stays all the same.
#[test]
fn test_unreceipted_v2_transcript_never_promises_delivery() {
    for mode in MODES {
        for age in [30, 61] {
            let mut state = SessionState::new();
            crate::retention::turns(&mut state, 12, 1_000, |turn| match turn {
                0 => now() - TimeDelta::seconds(age),
                _ => old(),
            });
            let is_eager = mode == RetentionMode::FollowCompaction;
            if is_eager {
                state = edit(&state, |raw| {
                    for entry in 0..2 {
                        let message = &mut raw["data"]["conversationHistory"][entry]["messages"][0];
                        message["extensionData"] = json!({"_excluded": true});
                    }
                });
            }
            let budget = if is_eager {
                StateBudget::Off
            } else {
                StateBudget::Bytes(12_000)
            };
            assert_eq!(state.response("c0", now()).unwrap(), None);
            let rules = Retention::new().with_mode(mode).with_budget(budget);
            rules.enforce(&mut state, 0, None, now()).unwrap();
            let left = ids(&state);
            let has = |id: &str| left.iter().any(|known| known == id);
            let is_gone = is_eager || age == 61;
            assert_eq!(
                (has("u0"), has("a0")),
                (!is_gone, !is_gone),
                "{mode:?} {age}"
            );
            assert!(has("u11") && has("a11") && left.len() < 24);
            assert_eq!(state.response("c0", now()).unwrap(), None);
            let raw = Value::Object(state.json().clone());
            assert_eq!(raw["data"]["completionReceipts"], json!({}));
        }
    }
    // The helper is the same for one message.
    assert_eq!(text("a", "user", "b")["messageId"], "a");
}
