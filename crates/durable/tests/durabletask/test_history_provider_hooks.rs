//! What a strategy takes away, and what it writes.

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt, History, Session};
use agent_framework_durable::{HistoryMode, Retention, RetentionMode, SessionState};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::history::{loaded, loaded_texts, message, names, rows, saved_marks, summary, work};
use crate::host::Host;
use crate::retention::{call, count, edit, ids, now, old, push, request, respond, result, text};
use crate::service::{Control, builder, durable, saved_session};
use crate::watch::Watch;

const MODES: [RetentionMode; 2] = [RetentionMode::KeepAll, RetentionMode::FollowCompaction];

fn prune(state: &mut SessionState, mode: RetentionMode) {
    let rules = Retention::new().with_mode(mode);
    rules.enforce(state, 0, Some("current"), now()).unwrap();
}

fn drop_from(state: &mut SessionState, gone: &[&str]) {
    work(state, |messages| {
        messages.retain(|message| !gone.contains(&message.message_id.as_deref().unwrap()));
    });
}

#[test]
fn test_list_removal_prunes_only_complete_atomic_groups_and_keeps_floor() {
    for removed in [&[][..], &["call"], &["result"], &["call", "result"]] {
        let mut state = SessionState::new();
        push(
            &mut state,
            "request",
            Some("system"),
            old(),
            &[text("system", "system", "instructions")],
        );
        respond(&mut state, "old", [call(false, "call", "t", 0)]);
        respond(&mut state, "old", [result(false, "result", "t")]);
        push(
            &mut state,
            "request",
            Some("current"),
            old(),
            &[text("input", "user", "current")],
        );
        push(
            &mut state,
            "response",
            Some("current"),
            old(),
            &[text("answer", "assistant", "answer")],
        );
        // Nobody can take away the instructions or the newest turn.
        let gone = [removed, &["system", "input", "answer"]].concat();
        drop_from(&mut state, &gone);
        prune(&mut state, RetentionMode::FollowCompaction);
        let is_whole = removed.len() == 2;
        let left: &[&str] = if is_whole {
            &["system", "input", "answer"]
        } else {
            &["system", "call", "result", "input", "answer"]
        };
        assert_eq!(ids(&state), left);
        assert_eq!(count(&state), if is_whole { json!(2) } else { Value::Null });
    }
}

#[test]
fn test_removed_summary_revision_stays_excluded_without_rewriting_backlinks() {
    for is_grouped in [false, true] {
        for mode in MODES {
            let links = |saved: &Value| {
                if is_grouped {
                    saved["_group"].clone()
                } else {
                    saved.clone()
                }
            };
            let link = |message: &mut Message| {
                let by = json!({"_summarized_by_summary_id": "summary"});
                message
                    .additional_properties
                    .extend(crate::history::marks(is_grouped, "source", &by));
            };
            let mut state = SessionState::new();
            push(
                &mut state,
                "request",
                Some("seed"),
                old(),
                &[text("user", "user", "question")],
            );
            push(
                &mut state,
                "response",
                Some("seed"),
                old(),
                &[text("assistant", "assistant", "answer")],
            );
            push(
                &mut state,
                "request",
                Some("current"),
                old(),
                &[text("current", "user", "current")],
            );
            work(&mut state, |messages| {
                link(&mut messages[0]);
                let mut first = summary("first summary", "summary", &["user"], is_grouped);
                first
                    .additional_properties
                    .insert("future".to_owned(), json!({"keep": [1]}));
                messages.insert(1, first);
            });
            work(&mut state, |messages| {
                messages.remove(1);
                link(&mut messages[1]);
                messages.insert(
                    2,
                    summary("second summary", "summary", &["assistant"], is_grouped),
                );
            });
            let second = names(&state)[3].clone();
            assert_ne!(second, "summary");
            prune(&mut state, mode);
            let saved = saved_marks(&state);
            assert_eq!(
                links(&saved["user"])["_summarized_by_summary_id"],
                "summary"
            );
            assert_eq!(
                links(&saved["assistant"])["_summarized_by_summary_id"],
                second.as_str()
            );
            assert_eq!(
                links(&saved[&second])["_summary_of_message_ids"],
                json!(["assistant"])
            );
            if mode == RetentionMode::FollowCompaction {
                assert!(saved.get("summary").is_none());
            } else {
                assert_eq!(saved["summary"]["_excluded"], true);
                assert_eq!(saved["summary"]["future"], json!({"keep": [1]}));
                assert_eq!(
                    links(&saved["summary"])["_summary_of_message_ids"],
                    json!(["user"])
                );
            }
            assert_eq!(
                loaded_texts(&state)
                    .iter()
                    .filter(|text| *text == "second summary")
                    .count(),
                1
            );
        }
    }
}

#[test]
fn test_stale_summary_removed_from_storage_is_not_reinserted() {
    let mut state = SessionState::new();
    push(
        &mut state,
        "compaction",
        None,
        old(),
        &[text("summary", "assistant", "old summary")],
    );
    request(&mut state, "current");
    let messages = loaded(&state);
    let mut state = edit(&state, |raw| {
        raw["data"]["conversationHistory"]
            .as_array_mut()
            .unwrap()
            .remove(0);
    });
    let before = state.clone();
    let end = crate::history::end(None);
    agent_framework_durable::history::save(&mut state, &messages, end).unwrap();
    assert_eq!(state, before);
}

#[test]
fn test_unloaded_empty_payload_is_not_mistaken_for_a_strategy_removal() {
    for mode in MODES {
        let mut state = SessionState::new();
        let empty = json!({
            "role": "user", "messageId": "empty", "contents": [], "extensionData": {"future": {"keep": [1]}},
        });
        push(&mut state, "request", Some("old"), old(), &[empty]);
        request(&mut state, "current");
        let before = state.clone();
        assert_eq!(loaded(&state).len(), 1);
        work(&mut state, |_| {});
        prune(&mut state, mode);
        assert_eq!(state, before);
    }
}

#[test]
fn test_missing_shared_entry_timestamps_do_not_fabricate_wallclock_identity() {
    let entry = |number: usize| {
        json!({
            "$type": "compaction",
            "messages": [{"role": "assistant", "contents": [{"$type": "text", "text": "same"}]}],
            "futureSibling": {"occurrence": number, "opaque": [null, false]},
        })
    };
    let seed = edit(&SessionState::new(), |raw| {
        raw["data"]["conversationHistory"] = json!([entry(0), entry(1)]);
    });
    let mut states = [seed.clone(), seed];
    for state in &mut states {
        work(state, |messages| assert_eq!(messages.len(), 2));
        let own = names(state);
        assert!(own[0] != own[1] && !own[0].is_empty());
        for (number, entry) in state.entries().enumerate() {
            assert_eq!(entry.created_at(), None);
            assert_eq!(entry.json()["futureSibling"]["occurrence"], number);
        }
    }
    assert_eq!(states[0], states[1]);
}

#[test]
fn test_eager_pruning_holds_excluded_pending_tool_groups() {
    for is_answered in [false, true] {
        let mut state = SessionState::new();
        respond(&mut state, "old", [call(false, "call", "pending", 0)]);
        if is_answered {
            respond(&mut state, "old", [result(false, "result", "pending")]);
        }
        request(&mut state, "newest");
        drop_from(&mut state, &["call", "result"]);
        prune(&mut state, RetentionMode::FollowCompaction);
        let left: &[&str] = if is_answered {
            &["newest"]
        } else {
            &["call", "newest"]
        };
        assert_eq!(ids(&state), left);
        assert_eq!(
            count(&state),
            if is_answered { json!(2) } else { Value::Null }
        );
    }
}

#[test]
fn test_eager_pruning_preserves_noncontiguous_saved_groups_and_envelope_metadata() {
    for is_held in [false, true] {
        let group = |id: &str, role: &str| {
            let mut message = text(id, role, id);
            message["extensionData"] = json!({"_group": {"id": "persisted-atomic"}});
            message
        };
        let mut state = SessionState::new();
        push(
            &mut state,
            "request",
            Some("old"),
            old(),
            &[group("first", "user")],
        );
        push(
            &mut state,
            "request",
            Some("unrelated"),
            old(),
            &[text("middle", "user", "included")],
        );
        let role = if is_held { "system" } else { "user" };
        push(
            &mut state,
            "request",
            Some("old"),
            old(),
            &[group("partner", role)],
        );
        request(&mut state, "newest");
        let mut state = edit(&state, |raw| {
            let entry = &mut raw["data"]["conversationHistory"][0];
            entry["extensionData"] = json!({"envelope": {"keep": [null, false]}});
            entry["futureEnvelope"] = json!([0, "雪"]);
        });
        let mut envelope = state.entries().next().unwrap().json().clone();
        drop_from(&mut state, &["first", "partner"]);
        prune(&mut state, RetentionMode::FollowCompaction);
        let left: &[&str] = if is_held {
            &["first", "middle", "partner", "newest"]
        } else {
            &["middle", "newest"]
        };
        assert_eq!(ids(&state), left);
        if !is_held {
            envelope.insert("messages".to_owned(), json!([]));
            assert_eq!(state.entries().next().unwrap().json(), &envelope);
        }
    }
}

#[test]
fn test_version_two_rejects_unsupported_entry_instead_of_compacting_it() {
    let mut raw = SessionState::new().into_json();
    raw["data"]["conversationHistory"] =
        json!([{"$type": "futureKind", "payload": {"keep": [null, false]}}]);
    SessionState::from_json(raw).unwrap_err();
    let mut state = SessionState::new();
    let entry = json!({"$type": "futureKind", "payload": {}})
        .as_object()
        .cloned()
        .unwrap();
    state.push(entry).unwrap_err();
    assert_eq!(state, SessionState::new());
}

#[test]
fn test_after_strategy_list_removal_survives_cold_next_turn() {
    for mode in MODES {
        let source = json!({
            "future": {"safe": [null, false, 3, {"nested": "kept"}]},
            "_group": {"_summarized_by_summary_id": "kept"},
        });
        let marked = |id: &str, role: &str| {
            let mut message = text(id, role, id);
            message["extensionData"] = source.clone();
            message
        };
        let mut state = SessionState::new();
        push(
            &mut state,
            "request",
            Some("system"),
            old(),
            &[text("system", "system", "instructions")],
        );
        push(
            &mut state,
            "request",
            Some("seed"),
            old(),
            &[marked("user", "user")],
        );
        push(
            &mut state,
            "response",
            Some("seed"),
            old(),
            &[marked("assistant", "assistant")],
        );
        let mut kept = text("kept", "assistant", "old summary");
        kept["extensionData"] =
            json!({"_group": {"_summary_of_message_ids": ["user", "assistant"]}});
        push(&mut state, "compaction", None, old(), &[kept]);
        work(&mut state, |messages| {
            messages.retain(|message| {
                !matches!(message.message_id.as_deref(), Some("user" | "assistant"))
            });
            messages.push(message("user", "current", "input"));
            messages.push(message("assistant", "answer", "answer"));
        });
        prune(&mut state, mode);
        if mode == RetentionMode::KeepAll {
            let mut hidden = source.clone();
            hidden["_excluded"] = true.into();
            let saved = saved_marks(&state);
            assert_eq!((&saved["user"], &saved["assistant"]), (&hidden, &hidden));
        } else {
            assert_eq!(ids(&state), ["system", "kept", "input", "answer"]);
            assert_eq!(count(&state), 2);
        }
        let shown = loaded(&state).into_iter();
        let shown =
            shown.filter(|message| !message.additional_properties.contains_key("_excluded"));
        let shown: Vec<_> = shown.map(|message| message.text()).collect();
        assert_eq!(shown, ["instructions", "old summary", "current", "answer"]);
        assert_eq!(
            rows(&state).last().unwrap()["contents"][0]["text"],
            "answer"
        );
    }
}

#[tokio::test]
async fn test_implicit_history_matches_core_first_turn_after_strategy() {
    for is_per_call in [false, true] {
        let mut seen = Vec::new();
        for is_durable in [false, true] {
            let watch = Watch::default();
            let client = FakeClient::new([say("answer-1"), say("answer-2")]);
            let agent = builder(&client)
                .provider(watch.after())
                .save_each_call(is_per_call);
            if is_durable {
                let mut host = Host::new(durable(agent));
                host.say("first", "c0").await;
                host.say("second", "c1").await;
            } else {
                let (agent, session) = (agent.build().unwrap(), Session::new());
                agent.run("first").session(&session).await.unwrap();
                agent.run("second").session(&session).await.unwrap();
            }
            seen.push(watch.seen());
        }
        assert_eq!(seen[0], seen[1]);
        assert!(
            seen[0]
                .concat()
                .starts_with(&["first".to_owned(), "answer-1".to_owned()])
        );
    }
}

#[tokio::test]
async fn test_explicit_history_registration_order_is_not_rewritten() {
    for is_history_first in [false, true] {
        let watch = Watch::default();
        let client = FakeClient::new([say("answer-1")]);
        let history = History::new(SessionHistory::with_id("chosen"));
        let compaction = watch.after().with_history_id("chosen");
        let agent = if is_history_first {
            builder(&client).provider(history).provider(compaction)
        } else {
            builder(&client).provider(compaction).provider(history)
        };
        let mode = HistoryMode::Session("chosen".to_owned());
        let mut host = Host::new(durable(agent).with_history(mode));
        host.say("first", "c0").await;
        // After a run the last provider is the first one. So behind the history a compaction comes too early.
        assert_eq!(watch.seen().is_empty(), is_history_first);
        assert_eq!(host.talk().len(), 2);
    }
}

/// A history of the program in the session, under its own key, stays there.
#[tokio::test]
async fn test_custom_memory_hooks_and_transcript_survive_entity_cold_reload() {
    for is_per_call in [false, true] {
        let client = FakeClient::new(["answer-1", "answer-2"].map(say));
        let (control, own) = (Control::default(), "custom-history");
        let agent = || {
            let agent = builder(&client)
                .provider(History::new(SessionHistory::with_id(own)))
                .provider(control.clone())
                .save_each_call(is_per_call);
            let retention = Retention::new().with_mode(RetentionMode::FollowCompaction);
            durable(agent).with_retention(retention)
        };
        let mut host = Host::new(agent());
        for turn in 1..=2 {
            host.agent = agent();
            host.say(&format!("turn-{turn}"), &format!("c{turn}")).await;
            assert_eq!(host.talk().len(), 0);
            let state = &saved_session(&host)["state"];
            assert_eq!(state["control"]["after_runs"], turn);
            let messages = state[own]["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 2 * turn);
        }
        let requests = client.requests();
        let sent = requests[1].messages.visible().map(Message::text);
        assert_eq!(sent.collect::<Vec<_>>(), ["turn-1", "answer-1", "turn-2"]);
    }
}
