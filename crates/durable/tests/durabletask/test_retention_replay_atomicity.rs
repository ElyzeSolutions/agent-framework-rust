//! What the model gets again decides which messages belong together.

use agent_framework_core::types::{Content, ContentKind, ErrorContent, Message, ReasoningContent};
use agent_framework_durable::SessionState;
use serde_json::{Value, json};

use crate::retention::{
    KINDS, call, edit, hide, ids, json_size, old, press, prune, push, refused, request, respond,
    result, size, text, without,
};

const TIGHT: (f64, f64) = (1.0, 0.9);

fn thought(text: &str) -> Content {
    Content::new(ContentKind::Reasoning(ReasoningContent {
        text: Some(text.to_owned()),
        ..ReasoningContent::default()
    }))
}

fn named(mut message: Message, id: &str) -> Message {
    message.message_id = Some(id.to_owned());
    message
}

fn failure(id: &str, chars: usize) -> Message {
    let error = ErrorContent {
        message: Some("e".repeat(chars)),
        ..ErrorContent::default()
    };
    let mut message = named(Message::assistant(""), id);
    message.contents = vec![Content::new(ContentKind::Error(error))];
    message
}

/// Gives the last entry another kind or other fields.
fn mark(state: &mut SessionState, change: impl FnOnce(&mut Value)) {
    *state = edit(state, |raw| {
        change(
            raw["data"]["conversationHistory"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap(),
        );
    });
}

/// A large call, a failed turn with the same call id, and the result.
fn pair(state: &mut SessionState, diagnostic: &str, has_gap: bool, has_reasoning: bool) {
    let mut needed = call(false, "needed-call", "t", 8_000);
    if has_reasoning {
        needed.contents.insert(0, thought("private reasoning"));
    }
    respond(state, "A", [needed]);
    if has_gap {
        request(state, "gap");
    }
    let copy = call(false, "diagnostic-call", "t", 0);
    match diagnostic {
        "error_response" => {
            respond(state, "B", [copy]);
            mark(state, |entry| entry["$type"] = "errorResponse".into());
        }
        "flagged_response" => {
            respond(state, "B", [copy]);
            mark(state, |entry| {
                entry["extensionData"] = json!({"durable_status": "error"});
            });
        }
        "error_content" => respond(state, "B", [failure("failure", 5), copy]),
        _ => {}
    }
    respond(state, "C", [result(false, "latest-result", "t")]);
}

#[test]
fn test_latest_result_protects_its_replayable_declaration() {
    for diagnostic in [
        "none",
        "error_response",
        "flagged_response",
        "error_content",
    ] {
        for has_gap in KINDS {
            for has_reasoning in KINDS {
                let mut state = SessionState::new();
                pair(&mut state, diagnostic, has_gap, has_reasoning);
                assert!(refused(&mut state, 3_000, TIGHT).floor > 8_000);
            }
        }
    }
}

fn old_turns(state: &mut SessionState) {
    respond(
        state,
        "old-tools",
        [
            call(false, "old-call", "t", 10_000),
            result(false, "old-result", "t"),
        ],
    );
    respond(
        state,
        "old-error",
        [call(false, "old-diagnostic", "unrelated", 10_000)],
    );
    mark(state, |entry| entry["$type"] = "errorResponse".into());
    push(
        state,
        "request",
        Some("old-prose"),
        old(),
        &[text("old-prose", "user", &"p".repeat(10_000))],
    );
}

#[test]
fn test_protected_replay_pair_does_not_pin_unrelated_tools_errors_or_prose() {
    let mut state = SessionState::new();
    old_turns(&mut state);
    pair(&mut state, "error_response", false, true);
    let gone = ["old-call", "old-result", "old-diagnostic", "old-prose"].map(str::to_owned);
    let expected = without(&state, &gone);
    assert_eq!(press(&mut state, 14_000, TIGHT).unwrap(), 4);
    assert_eq!(Value::Object(state.json().clone()), expected);
    assert_eq!(press(&mut state, 14_000, TIGHT).unwrap(), 0);
}

#[test]
fn test_old_replay_and_physical_reasoning_links_evict_together_across_a_gap() {
    let mut state = SessionState::new();
    let mut reasoning = named(Message::assistant(""), "reasoning");
    reasoning.contents = vec![thought("private prefix")];
    respond(&mut state, "reasoning", [reasoning]);
    pair(&mut state, "error_response", true, true);
    request(&mut state, "current");
    let expected = without(
        &state,
        &["reasoning", "needed-call", "latest-result"].map(str::to_owned),
    );
    let budget = size(&state) - 1;
    assert_eq!(press(&mut state, budget, (1.0, 0.99)).unwrap(), 3);
    assert_eq!(Value::Object(state.json().clone()), expected);
}

#[test]
fn test_saved_diagnostic_links_protect_only_their_persisted_group() {
    for guard in ["system", "user"] {
        let group = json!({"_group": {"id": "saved-guard", "future": [false, 0, 0.0]}});
        let mut state = SessionState::new();
        pair(&mut state, "error_response", false, true);
        let mut state = edit(&state, |raw| {
            raw["data"]["conversationHistory"][1]["messages"][0]["extensionData"] = group.clone();
        });
        push(
            &mut state,
            "request",
            Some("eligible"),
            old(),
            &[text("eligible", "user", &"p".repeat(4_000))],
        );
        let mut held = text("guard", guard, "guard");
        held["extensionData"] = group;
        push(&mut state, "request", Some("guard"), old(), &[held]);
        if guard == "system" {
            request(&mut state, "current");
        }
        let expected = without(&state, &["needed-call", "latest-result"].map(str::to_owned));
        assert_eq!(press(&mut state, 10_000, TIGHT).unwrap(), 2);
        assert_eq!(Value::Object(state.json().clone()), expected);
    }
}

#[test]
fn test_failed_plan_leaves_raw_state_and_original_objects_unchanged() {
    let mut state = SessionState::new();
    old_turns(&mut state);
    pair(&mut state, "error_response", false, true);
    refused(&mut state, 8_000, TIGHT);
}

#[test]
fn test_excluded_duplicate_call_cannot_hide_the_default_replay_link() {
    for is_result_newest in KINDS {
        let mut excluded = call(false, "excluded-call", "t", 0);
        hide([&mut excluded]);
        let mut state = SessionState::new();
        respond(&mut state, "A", [call(false, "needed-call", "t", 8_000)]);
        respond(&mut state, "B", [excluded]);
        respond(&mut state, "C", [result(false, "latest-result", "t")]);
        if !is_result_newest {
            request(&mut state, "current");
        }
        assert!(refused(&mut state, 3_000, TIGHT).floor > 8_000);
    }
}

#[test]
fn test_error_classified_response_is_retained_or_evicted_as_a_whole() {
    for is_held in KINDS {
        let group = json!({"_group": {"id": "failure-guard"}});
        let mut state = SessionState::new();
        let diagnostic = named(
            Message::assistant("diagnostic, not a successful answer"),
            "D",
        );
        respond(&mut state, "failed", [failure("E", 8_000), diagnostic]);
        mark(&mut state, |entry| {
            entry["futureEnvelope"] = json!({"values": [null, false, 0, 0.0]});
            if is_held {
                entry["messages"][1]["extensionData"] = group.clone();
            }
        });
        request(&mut state, "current");
        if is_held {
            mark(&mut state, |entry| {
                entry["messages"][0]["extensionData"] = group;
            });
            refused(&mut state, 3_000, TIGHT);
        } else {
            let budget = size(&state) - 1;
            assert_eq!(press(&mut state, budget, (1.0, 0.99)).unwrap(), 2);
            let entry = state.entries().next().unwrap().json().clone();
            assert_eq!(entry["messages"], json!([]));
            assert_eq!(
                entry["futureEnvelope"],
                json!({"values": [null, false, 0, 0.0]})
            );
            assert_eq!(ids(&state), ["current"]);
        }
    }
}

/// A form that this program cannot read. Nobody may look into an entry that the model does not get.
fn broken() -> Value {
    json!({"profile": "agent-framework-python.core-fields", "version": 1, "fields": null})
}

#[test]
fn test_eager_prune_saved_group_includes_nonreplayable_physical_partners() {
    for partner in ["included", "error", "system", "excluded"] {
        let mut candidate = text("candidate", "user", "excluded candidate");
        candidate["extensionData"] = json!({"_excluded": true, "_group": {"id": "g"}});
        let role = if partner == "system" {
            "system"
        } else {
            "assistant"
        };
        let mut other = text("partner", role, "saved partner");
        other["extensionData"] = json!({"_group": {"id": "g", "futureGroup": [false, 0, 0.0]}});
        if matches!(partner, "system" | "excluded") {
            other["extensionData"]["_excluded"] = true.into();
        }
        if partner == "error" {
            other["contents"][0]["pythonCoreFields"] = broken();
        }
        let kind = if partner == "error" {
            "errorResponse"
        } else {
            "response"
        };
        let mut state = SessionState::new();
        push(
            &mut state,
            "request",
            Some("candidate"),
            old(),
            &[candidate],
        );
        request(&mut state, "gap");
        push(&mut state, kind, Some("partner"), old(), &[other]);
        mark(&mut state, |entry| {
            entry["futureEnvelope"] = json!([null, false, 0, 0.0]);
        });
        request(&mut state, "current");
        let before = state.clone();
        if partner == "excluded" {
            assert_eq!(prune(&mut state), 2);
            assert_eq!(ids(&state), ["gap", "current"]);
            assert_eq!(state.message_count(), 3);
        } else {
            assert_eq!(prune(&mut state), 0, "{partner}");
            assert_eq!(state, before);
        }
    }
}

#[test]
fn test_pressure_treats_hidden_diagnostic_profiles_as_opaque_payloads() {
    for kind in ["error_response", "flagged_response", "error_content"] {
        for version in [Value::Null, 1.into(), 999.into()] {
            for is_held in KINDS {
                let mut state = SessionState::new();
                let first = if kind == "error_content" {
                    failure("failure", 5)
                } else {
                    named(Message::assistant("failed"), "failure")
                };
                respond(
                    &mut state,
                    "failed",
                    [
                        first,
                        named(Message::assistant("d".repeat(8_000)), "diagnostic"),
                    ],
                );
                let group = json!({"_group": {"id": "diagnostic-guard"}});
                mark(&mut state, |entry| {
                    let mut profile = broken();
                    profile["version"] = version.clone();
                    let content = &mut entry["messages"][1]["contents"][0];
                    content["pythonCoreFields"] = if version.is_null() {
                        Value::Null
                    } else {
                        profile
                    };
                    entry["futureEnvelope"] = json!([null, false, 0, 0.0]);
                    match kind {
                        "error_response" => entry["$type"] = "errorResponse".into(),
                        "flagged_response" => {
                            entry["extensionData"] = json!({"durable_status": "error"});
                        }
                        _ => {}
                    }
                    if is_held {
                        entry["messages"][1]["extensionData"] = group.clone();
                    }
                });
                push(
                    &mut state,
                    "request",
                    Some("old-prose"),
                    old(),
                    &[text("old-prose", "user", &"p".repeat(10_000))],
                );
                request(&mut state, "current");
                if is_held {
                    mark(&mut state, |entry| {
                        entry["messages"][0]["extensionData"] = group;
                    });
                }
                let gone: &[&str] = if is_held {
                    &["old-prose"]
                } else {
                    &["failure", "diagnostic"]
                };
                assert_eq!(press(&mut state, 14_000, TIGHT).unwrap(), gone.len());
                let left: &[&str] = if is_held {
                    &["failure", "diagnostic", "current"]
                } else {
                    &["old-prose", "current"]
                };
                assert_eq!(ids(&state), left);
                assert_eq!(
                    state.entries().next().unwrap().json()["futureEnvelope"],
                    json!([null, false, 0, 0.0])
                );
                assert!(json_size(&Value::Object(state.json().clone())) < 12_600);
            }
        }
    }
}

#[test]
fn test_pressure_does_not_hide_invalid_replayable_profiles() {
    for (kind, role) in [("request", "user"), ("response", "assistant")] {
        let mut message = text("invalid", role, &"p".repeat(8_000));
        message["contents"][0]["pythonCoreFields"] = broken();
        let mut state = SessionState::new();
        push(&mut state, kind, Some("invalid"), old(), &[message]);
        request(&mut state, "current");
        let before = state.clone();
        let error = press(&mut state, 3_000, TIGHT).unwrap_err();
        assert!(error.to_string().contains("pythonCoreFields"), "{error}");
        assert_eq!(state, before);
    }
}

#[test]
fn test_eager_prune_keeps_pending_calls_and_never_deletes_included_messages() {
    for is_hidden in KINDS {
        let mut messages = [
            call(false, "pending", "pending", 0),
            call(false, "completed", "completed", 0),
            result(false, "result", "completed"),
        ];
        if is_hidden {
            hide(&mut messages);
        }
        let [pending, completed, result] = messages;
        let mut state = SessionState::new();
        respond(&mut state, "pending", [pending]);
        respond(&mut state, "completed", [completed, result]);
        request(&mut state, "current");
        assert_eq!(prune(&mut state), if is_hidden { 2 } else { 0 });
        let left: &[&str] = if is_hidden {
            &["pending", "current"]
        } else {
            &["pending", "completed", "result", "current"]
        };
        assert_eq!(ids(&state), left);
    }
}
