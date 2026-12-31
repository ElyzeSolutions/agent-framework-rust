//! Summaries and their sources keep their links.

use agent_framework_core::types::Message;
use agent_framework_durable::SessionState;
use chrono::Utc;
use serde_json::{Value, json};

use crate::history::{
    answer, check_quiet, loaded, marks, message, names, properties, rows, saved_marks, summary,
    turn, work,
};
use crate::retention::{old, push, text};

/// The name of a second summary with a known id.
fn revised(number: usize) -> String {
    format!("durable_revision_compaction_current_{number}_0")
}

fn seed(messages: &[Value]) -> SessionState {
    let mut state = SessionState::new();
    push(&mut state, "request", Some("seed"), old(), messages);
    state
}

fn with_marks(mut message: Value, is_grouped: bool, group: &str, links: &Value) -> Value {
    message["extensionData"] = marks(is_grouped, group, links).into();
    message
}

#[test]
fn test_summary_candidate_cannot_shadow_its_loaded_source() {
    for is_grouped in [false, true] {
        for (id, is_first) in [("same", false), ("same", true), ("distinct", false)] {
            let mut state = seed(&[text("same", "user", "source")]);
            work(&mut state, |messages| {
                let link = json!({"_summarized_by_summary_id": id});
                let properties = &mut messages[0].additional_properties;
                properties.insert("_excluded".to_owned(), true.into());
                properties.extend(marks(is_grouped, "source-group", &link));
                messages.insert(
                    usize::from(!is_first),
                    summary("summary", id, &["same"], is_grouped),
                );
            });
            let name = if id == "same" {
                revised(0)
            } else {
                id.to_owned()
            };
            let order = if is_first {
                [name.as_str(), "same"]
            } else {
                ["same", name.as_str()]
            };
            assert_eq!(names(&state), order);
            assert_eq!(
                rows(&state)[usize::from(!is_first)]["messageId"],
                name.as_str()
            );
            let mut source = marks(
                is_grouped,
                "source-group",
                &json!({"_summarized_by_summary_id": name}),
            );
            source.insert("_excluded".to_owned(), true.into());
            let links = json!({"_summary_of_message_ids": ["same"]});
            let links = marks(is_grouped, &format!("group_{name}"), &links);
            assert_eq!(
                saved_marks(&state),
                json!({"same": source, name.as_str(): links})
            );
            let shown: Vec<_> = loaded(&state).iter().map(properties).collect();
            let all = saved_marks(&state);
            assert_eq!(shown, order.map(|name| all[name].clone()));
        }
    }
}

#[test]
fn test_same_flush_source_backlinks_do_not_depend_on_candidate_order() {
    for is_grouped in [false, true] {
        for source_first in [false, true] {
            for is_summary in [false, true] {
                let mut state = seed(&[text("same", "user", "unrelated")]);
                let mut links = json!({"_summarized_by_summary_id": "same"});
                if is_summary {
                    links["_summary_of_message_ids"] = json!([]);
                }
                let role = if is_summary { "assistant" } else { "user" };
                let mut source = message(role, "new source", "new-source");
                source.additional_properties = marks(is_grouped, "source-group", &links);
                let covers = summary("summary", "same", &["new-source"], is_grouped);
                work(&mut state, |messages| {
                    let new = if source_first {
                        [source, covers]
                    } else {
                        [covers, source]
                    };
                    messages.extend(new);
                });
                let place = if source_first { 2 } else { 1 };
                let name = names(&state)[place].clone();
                assert!(name.starts_with("durable_revision_compaction_current_"));
                let mut order = vec!["same", "new-source"];
                order.insert(place, &name);
                assert_eq!(names(&state), order);
                links["_summarized_by_summary_id"] = name.as_str().into();
                let covers = json!({"_summary_of_message_ids": ["new-source"]});
                assert_eq!(
                    saved_marks(&state),
                    json!({
                        "same": {},
                        "new-source": marks(is_grouped, "source-group", &links),
                        name.as_str(): marks(is_grouped, &format!("group_{name}"), &covers),
                    })
                );
            }
        }
    }
}

#[test]
fn test_loaded_source_wins_over_new_candidates_with_the_same_public_id() {
    for is_grouped in [false, true] {
        for source_first in [false, true] {
            for is_summary in [false, true] {
                let by = |id: &str| json!({"_summarized_by_summary_id": id});
                let of = |id: &str| json!({"_summary_of_message_ids": [id]});
                let old_source = text("old-source", "user", "old source");
                let old_summary = text("same", "assistant", "old summary");
                let existing = text("new-source", "user", "existing source");
                let mut state = seed(&[
                    with_marks(old_source, is_grouped, "old-source-group", &by("same")),
                    with_marks(old_summary, is_grouped, "group_same", &of("old-source")),
                    with_marks(existing, is_grouped, "existing-group", &by("same")),
                ]);
                let before = rows(&state);
                let mut links = by("same");
                if is_summary {
                    links["_summary_of_message_ids"] = json!([]);
                }
                let role = if is_summary { "assistant" } else { "user" };
                let mut source = message(role, "pending source", "new-source");
                source.additional_properties = marks(is_grouped, "pending-group", &links);
                let covers = summary("new summary", "same", &["new-source"], is_grouped);
                work(&mut state, |messages| {
                    let new = if source_first {
                        [source, covers]
                    } else {
                        [covers, source]
                    };
                    messages.extend(new);
                });
                let after = rows(&state);
                assert_eq!(after[..2], before[..2]);
                let (place, other) = if source_first { (4, 3) } else { (3, 4) };
                let name = names(&state)[place].clone();
                let source = names(&state)[other].clone();
                assert_eq!(after[place]["messageId"], name.as_str());
                assert!(source != "new-source" && source != name);
                let public = if is_summary {
                    source.as_str()
                } else {
                    "new-source"
                };
                assert_eq!(after[other]["messageId"], public);
                let existing = marks(is_grouped, "existing-group", &by(&name));
                assert_eq!(after[2]["extensionData"], Value::Object(existing));
                let group = if is_summary {
                    format!("group_{source}")
                } else {
                    "pending-group".to_owned()
                };
                assert_eq!(
                    after[other]["extensionData"],
                    Value::Object(marks(is_grouped, &group, &links))
                );
            }
        }
    }
}

#[test]
fn test_loaded_summary_revision_repairs_the_original_named_occurrence() {
    for is_grouped in [false, true] {
        for source_first in [false, true] {
            let by = |id: &str| json!({"_summarized_by_summary_id": id});
            let mut leaf = with_marks(
                text("leaf-public", "user", "leaf"),
                is_grouped,
                "leaf-group",
                &by("source"),
            );
            leaf["pythonHistoryId"] = "leaf".into();
            leaf["pythonHistoryIdentity"] =
                json!({"profile": "agent-framework-python.history-identity", "version": 1});
            let mut state = seed(&[leaf]);
            let mut links =
                json!({"_summary_of_message_ids": ["leaf"], "_summarized_by_summary_id": "same"});
            let mut source = text("source", "assistant", "stored source summary");
            source = with_marks(source, is_grouped, "source-group", &links);
            source["extensionData"]["opaque"] = json!({"values": [false, 0, 0.0, null]});
            let of_source = json!({"_summary_of_message_ids": ["source"]});
            let previous = text("same", "assistant", "previous summary");
            let previous = with_marks(previous, is_grouped, "group_same", &of_source);
            push(
                &mut state,
                "compaction",
                None,
                old(),
                &[source, previous.clone()],
            );

            work(&mut state, |messages| {
                messages[1].contents = Message::assistant("revised source summary").contents;
                let new = summary("new summary", "same", &["source"], is_grouped);
                messages.insert(if source_first { 2 } else { 0 }, new);
            });
            let (revision, name) = if source_first {
                (revised(0), revised(1))
            } else {
                (revised(1), revised(0))
            };
            let order = if source_first {
                ["leaf", &revision, &name, "source", "same"]
            } else {
                [&name, "leaf", &revision, "source", "same"]
            };
            assert_eq!(names(&state), order);
            let opaque = json!({"values": [false, 0, 0.0, null]});
            let mut new = marks(is_grouped, &format!("group_{revision}"), &links);
            new.insert("opaque".to_owned(), opaque.clone());
            links["_summarized_by_summary_id"] = name.as_str().into();
            let mut hidden = marks(is_grouped, "source-group", &links);
            hidden.insert("opaque".to_owned(), opaque);
            hidden.insert("_excluded".to_owned(), true.into());
            assert_eq!(
                saved_marks(&state),
                json!({
                    "leaf": marks(is_grouped, "leaf-group", &by(&revision)),
                    "source": hidden,
                    "same": previous["extensionData"],
                    revision.as_str(): new,
                    name.as_str(): marks(is_grouped, &format!("group_{name}"), &of_source),
                })
            );
        }
    }
}

#[test]
fn test_loaded_content_metadata_revision_is_json_exact() {
    let values = [
        json!(false),
        json!(0),
        json!(0.0),
        json!(null),
        json!([]),
        json!({"a": 1}),
    ];
    for before in &values {
        for after in &values {
            let mut stored = text("summary", "assistant", "words");
            stored["contents"][0]["extensionData"] = json!({"value": before});
            stored["extensionData"] = json!({"_summary_of_message_ids": ["gone"]});
            let mut state = seed(&[stored]);
            work(&mut state, |messages| {
                let properties = &mut messages[0].contents[0].additional_properties;
                properties.insert("value".to_owned(), after.clone());
            });
            let count = if serde_json::to_string(before).unwrap()
                == serde_json::to_string(after).unwrap()
            {
                1
            } else {
                2
            };
            assert_eq!(names(&state).len(), count, "{before} {after}");
        }
    }
}

#[test]
fn test_normal_response_append_matches_direct_timestamp_contract() {
    let exact = "2026-09-18T01:02:03.123456789+05:30";
    let naive = "2026-09-18T01:02:03";
    let zone = "2026-09-18T01:02:03+00:00";
    for (own, expected) in [
        (Some(exact), Some(exact)),
        (Some(naive), Some(zone)),
        (Some("no time"), None),
        (None, None),
    ] {
        let mut answer = answer("answer");
        answer.created_at = own.map(str::to_owned);
        let mut state = SessionState::new();
        turn(&mut state, vec![], &answer);
        let mut direct = SessionState::new();
        direct
            .add_response("current", &answer, crate::retention::now())
            .unwrap();
        let at = |state: &SessionState| {
            let entry = state.entries().next().unwrap();
            entry.created_at().unwrap().to_owned()
        };
        assert_eq!(at(&state), at(&direct));
        match expected {
            Some(expected) => assert_eq!(at(&state), expected),
            None => assert_eq!(
                at(&state).parse::<chrono::DateTime<Utc>>().unwrap(),
                crate::retention::now()
            ),
        }
        check_quiet(&state);
    }
}
