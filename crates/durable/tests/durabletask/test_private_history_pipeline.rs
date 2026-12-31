//! Names of messages, and summaries in the middle of an entry.

mod core_hooks;

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_agent::SessionHistory;
use agent_framework_compaction::{CompactionProvider, SummarizationStrategy};
use agent_framework_core::types::{Message, Result, UsageDetails};
use agent_framework_core::{BoxFuture, ContextProvider, History, SaveContext, Turn};
use agent_framework_durable::{HistoryMode, SessionState};
use agent_framework_testkit::{FakeClient, Reply, describe, results, say, tool};
use serde_json::{Value, json};

use crate::history::{
    answer, check_quiet, kinds, loaded, loaded_texts, message, names, properties, rows,
    saved_marks, summary, turn, work,
};
use crate::host::{Host, chat};
use crate::retention::{edit, old, push, text};
use crate::service::{Store, builder, durable, kept, storing};
use crate::test_invocation_safety::{call_lookup, failure};

#[test]
fn test_generic_save_appends_anonymous_messages_with_stable_write_time_ids() {
    let mut state = SessionState::new();
    let same = || Message::user("repeat");
    let kept = turn(&mut state, vec![same(), same()], &answer("repeat"));
    assert!(kept.has_input(0) && kept.has_input(1) && !kept.has_input(2));
    let own = [
        "durable_request_current_0_0",
        "durable_request_current_0_1",
        "durable_response_current_1_0",
    ];
    assert_eq!(names(&state), own);
    for (row, name) in rows(&state).iter().zip(own) {
        assert!(row.get("messageId").is_none());
        assert_eq!(row["pythonHistoryId"], name);
    }
    check_quiet(&state);
    assert_eq!(loaded_texts(&state), ["repeat"; 3]);
    let ids: Vec<_> = loaded(&state)
        .into_iter()
        .map(|message| message.message_id.unwrap())
        .collect();
    assert_eq!(ids, own);
}

#[test]
fn test_reused_ids_get_internal_revisions_without_changing_external_ids() {
    let mut state = SessionState::new();
    for number in 1..3 {
        let mut answer = answer("");
        answer.messages = vec![message("assistant", &format!("answer {number}"), "shared")];
        turn(
            &mut state,
            vec![message("user", &format!("version {number}"), "shared")],
            &answer,
        );
    }
    let own = names(&state);
    assert_eq!(own[0], "shared");
    let rows = rows(&state);
    assert!(rows[0].get("pythonHistoryId").is_none());
    for (row, name) in rows.iter().zip(&own).skip(1) {
        assert!(name.starts_with("durable_revision_"), "{name}");
        assert_eq!(own.iter().filter(|other| *other == name).count(), 1);
        assert_eq!(row["messageId"], "shared");
        assert_eq!(row["pythonHistoryId"], name.as_str());
        let profile = json!({"profile": "agent-framework-python.history-identity", "version": 1});
        assert_eq!(row["pythonHistoryIdentity"], profile);
    }
    let texts = ["version 1", "answer 1", "version 2", "answer 2"];
    assert_eq!(loaded_texts(&state), texts);
    work(&mut state, |messages| {
        messages[2]
            .additional_properties
            .insert("mark".to_owned(), true.into());
    });
    let marked = saved_marks(&state);
    assert_eq!(marked[&own[2]], json!({"mark": true}));
    assert_eq!(marked["shared"], json!({}));
}

#[test]
fn test_generated_ids_reserve_supplied_ids_in_the_same_batch() {
    let taken = "durable_request_current_0_0";
    let mut state = SessionState::new();
    let inputs = vec![
        Message::user("anonymous"),
        message("user", "supplied", taken),
    ];
    turn(&mut state, inputs, &answer("done"));
    assert_eq!(names(&state)[..2], [format!("{taken}_1"), taken.to_owned()]);
}

#[test]
fn test_append_and_flush_never_alias_tool_payloads_or_response_annotations() {
    let mut state = SessionState::new();
    let mut answer = answer("done");
    let tags = |tags: &[&str]| json!({"trace": {"tags": tags}});
    answer.messages[0].additional_properties = tags(&["original"]).as_object().cloned().unwrap();
    answer.additional_properties = tags(&["whole"]).as_object().cloned().unwrap();
    turn(&mut state, vec![Message::user("input")], &answer);
    work(&mut state, |messages| {
        messages[1].additional_properties["trace"]["tags"]
            .as_array_mut()
            .unwrap()
            .push("later".into());
        messages[1]
            .contents
            .clone_from(&Message::assistant("an edit is not saved").contents);
    });
    let saved = saved_marks(&state);
    assert_eq!(
        saved["durable_response_current_1_0"],
        tags(&["original", "later"])
    );
    let entry = state.entries().last().unwrap();
    assert_eq!(entry.json()["extensionData"], tags(&["whole"]));
    assert_eq!(loaded_texts(&state), ["input", "done"]);
}

#[test]
fn test_reused_summary_ids_keep_older_links_and_original_contents() {
    for is_grouped in [false, true] {
        for is_removed in [false, true] {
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
            for (number, source) in ["user", "assistant"].into_iter().enumerate() {
                work(&mut state, |messages| {
                    if number == 1 && is_removed {
                        messages.retain(|message| message.message_id.as_deref() != Some("again"));
                    }
                    let is_source =
                        |message: &Message| message.message_id.as_deref() == Some(source);
                    let place = messages.iter().position(is_source).unwrap();
                    let link = json!({"_summarized_by_summary_id": "again"});
                    let properties = &mut messages[place].additional_properties;
                    properties.extend(crate::history::marks(is_grouped, source, &link));
                    properties.insert("_excluded".to_owned(), true.into());
                    messages[place].contents = Message::user("only for the run").contents;
                    let text = format!("summary {number}");
                    messages.insert(place + 1, summary(&text, "again", &[source], is_grouped));
                });
            }
            assert_eq!(
                loaded_texts(&state),
                ["question", "summary 0", "answer", "summary 1", "current"]
            );
            let second = names(&state)[3].clone();
            assert_ne!(second, "again");
            let saved = saved_marks(&state);
            let links = |id: &str| {
                if is_grouped {
                    saved[id]["_group"].clone()
                } else {
                    saved[id].clone()
                }
            };
            assert_eq!(links("user")["_summarized_by_summary_id"], "again");
            assert_eq!(
                links("assistant")["_summarized_by_summary_id"],
                second.as_str()
            );
            assert_eq!(links("again")["_summary_of_message_ids"], json!(["user"]));
            assert_eq!(
                links(&second)["_summary_of_message_ids"],
                json!(["assistant"])
            );
            let is_hidden = saved["again"].get("_excluded") == Some(&Value::Bool(true));
            assert_eq!(is_hidden, is_removed);
        }
    }
}

#[test]
fn test_multiple_mid_entry_summaries_keep_exact_order_metadata_and_receipts() {
    for kind in ["request", "response"] {
        for count in [2, 4] {
            for has_time in [false, true] {
                let items: Vec<_> = (0..count).map(|number| format!("item-{number}")).collect();
                let messages: Vec<_> = items.iter().map(|id| text(id, "user", id)).collect();
                let mut state = SessionState::new();
                push(&mut state, "request", Some("barrier"), old(), &[]);
                push(&mut state, kind, Some("old"), old(), &messages);
                push(
                    &mut state,
                    "request",
                    Some("current"),
                    old(),
                    &[text("current", "user", "current")],
                );
                let mut state = edit(&state, |raw| {
                    let entry = &mut raw["data"]["conversationHistory"][1];
                    entry["extensionData"] = json!({"envelope": {"tags": ["original"]}});
                    entry["futureField"] = json!({"keep": [1]});
                    if kind == "request" {
                        entry["orchestrationId"] = "workflow".into();
                        entry["responseSchema"] = json!({"type": "object"});
                    } else {
                        entry["usage"] = json!({"inputTokenCount": 7});
                    }
                    if !has_time {
                        entry.as_object_mut().unwrap().remove("createdAt");
                    }
                });
                let barrier = state.entries().next().unwrap().json().clone();
                let mut envelope = state.entries().nth(1).unwrap().json().clone();
                envelope.remove("messages");
                let mut order = Vec::new();
                work(&mut state, |messages| {
                    let mut new = Vec::new();
                    for (number, message) in std::mem::take(messages).into_iter().enumerate() {
                        order.push(message.message_id.clone().unwrap());
                        new.push(message);
                        if number + 1 < count {
                            let id = format!("summary-{number}");
                            new.push(message_of(&id));
                            order.push(id);
                        }
                    }
                    *messages = new;
                });
                assert_eq!(names(&state), order);
                assert_eq!(state.entries().next().unwrap().json(), &barrier);
                let parts: Vec<_> = state
                    .entries()
                    .filter(|entry| entry.correlation_id() == Some("old"))
                    .collect();
                assert_eq!(parts.len(), count);
                for part in parts {
                    assert_eq!(part.stored_messages().count(), 1);
                    let mut part = part.json().clone();
                    part.remove("messages");
                    assert_eq!(part, envelope);
                }
            }
        }
    }
}

fn message_of(id: &str) -> Message {
    message("assistant", id, id)
}

#[test]
fn test_summary_metadata_round_trips_through_storage_projection() {
    let mut state = SessionState::new();
    push(
        &mut state,
        "request",
        Some("seed"),
        old(),
        &[text("user", "user", "question")],
    );
    let mut new = summary("words", "summary", &["user"], true);
    new.additional_properties
        .insert("custom".to_owned(), json!({"nested": [1, null]}));
    let expected = Value::Object(new.additional_properties.clone());
    work(&mut state, |messages| messages.push(new));
    assert_eq!(kinds(&state), ["request", "compaction"]);
    assert_eq!(saved_marks(&state)["summary"], expected);
    assert_eq!(properties(&loaded(&state)[1]), expected);
}

#[test]
fn test_real_core_tool_loop_and_final_flush() {
    use crate::retention::{call, result};
    let mut state = SessionState::new();
    let mut answer = answer("done");
    let used: UsageDetails = serde_json::from_value(json!({"input_token_count": 3})).unwrap();
    answer.usage_details = Some(used);
    answer.messages.insert(0, result(false, "result", "t"));
    answer.messages.insert(0, call(false, "call", "t", 1));
    turn(
        &mut state,
        vec![message("user", "question", "input")],
        &answer,
    );
    assert_eq!(kinds(&state), ["request", "response"]);
    assert_eq!(names(&state)[..3], ["input", "call", "result"]);
    let entry = state.entries().last().unwrap();
    assert_eq!(entry.json()["usage"]["inputTokenCount"], 3);
    assert_eq!(entry.correlation_id(), Some("current"));
    check_quiet(&state);
}
