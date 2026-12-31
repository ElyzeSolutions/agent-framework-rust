//! Searches that the provider did itself.

use agent_framework_core::types::Content;
use agent_framework_foundry_hosting_responses::testkit::Tracker;
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use super::tracker::run;
use crate::support::cites::{FILE_SEARCH, WEB_SEARCH, file_search, file_search_item, found};
use crate::support::{bare, content, of_type, text, types};

/// The items that are complete, without the fields of each item.
fn done(events: &[Value]) -> Vec<Value> {
    let done = of_type(events, "response.output_item.done").into_iter();
    done.map(|event| bare(&event["item"])).collect()
}

/// The question and the results or the status of each search.
fn pairs(events: &[Value], field: &str) -> Vec<(Value, Value)> {
    let items = done(events).into_iter();
    items
        .map(|item| (item["queries"][0].clone(), item[field].clone()))
        .collect()
}

fn web_call(id: &str, arguments: Value) -> Content {
    content(json!({
        "type": "search_tool_call", "call_id": id, "tool_name": "web_search", "arguments": arguments,
    }))
}

fn web_result(id: &str, action: Value) -> Content {
    content(json!({
        "type": "search_tool_result", "call_id": id, "tool_name": "web_search",
        "result": {"action": action},
    }))
}

/// A result without a question.
fn plain_result(result: Value) -> Content {
    content(json!({
        "type": "search_tool_result", "call_id": FILE_SEARCH, "tool_name": "file_search",
        "result": result, "status": "completed",
    }))
}

#[test]
fn test_output_item_tracker_emits_native_file_search_call_with_results() {
    let [call, result] = file_search(FILE_SEARCH, "kestrel", "completed", json!([found()]));
    let (events, tracker) = run(&[call, text("Thinking."), result]);
    let last = types(&events).split_off(events.len() - 5);
    let expected = [
        "response.output_item.added",
        "response.file_search_call.in_progress",
        "response.file_search_call.searching",
        "response.file_search_call.completed",
        "response.output_item.done",
    ];
    assert_eq!(last, expected);
    let added = of_type(&events, "response.output_item.added")
        .pop()
        .unwrap();
    let expected = json!({
        "type": "file_search_call", "id": FILE_SEARCH, "status": "in_progress", "queries": ["kestrel"],
    });
    assert_eq!(bare(&added["item"]), expected);
    let expected = file_search_item(FILE_SEARCH, "kestrel", "completed", json!([found()]));
    assert_eq!(done(&events).pop().unwrap(), expected);
    assert_eq!(types(&tracker.items()), ["message", "file_search_call"]);
    assert_eq!(tracker.items()[1]["results"], json!([found()]));
}

#[test]
fn test_output_item_tracker_emits_native_web_search_call_action() {
    let action = json!({
        "type": "search", "query": "kestrel", "sources": [{"type": "url", "url": "https://example.com/"}],
    });
    let call = web_call(WEB_SEARCH, json!({"type": "search"}));
    let (events, _) = run(&[call, web_result(WEB_SEARCH, action.clone())]);
    let expected = [
        "response.output_item.added",
        "response.web_search_call.in_progress",
        "response.web_search_call.searching",
        "response.web_search_call.completed",
        "response.output_item.done",
    ];
    assert_eq!(types(&events), expected);
    let expected = json!({
        "type": "web_search_call", "id": WEB_SEARCH, "status": "completed", "action": action,
    });
    assert_eq!(done(&events), [expected]);
}

#[test]
fn test_output_item_tracker_omits_web_search_without_a_valid_action() {
    let wrong = [
        Value::Null,
        json!({}),
        json!({"type": "unknown"}),
        json!({"type": []}),
        json!({"type": "find_in_page", "url": "https://x.test"}),
    ];
    for arguments in wrong {
        for with_result in [false, true] {
            let mut contents = vec![web_call(WEB_SEARCH, arguments.clone())];
            contents.extend(with_result.then(|| web_result(WEB_SEARCH, json!({}))));
            let (_, tracker) = run(&contents);
            assert_eq!(tracker.items(), [] as [Value; 0], "{arguments}");
        }
    }
}

#[test]
fn test_web_search_uses_call_action_when_result_action_is_invalid() {
    let action = json!({"type": "search", "query": "kestrel"});
    for wrong in [json!({}), json!({"type": "invalid"})] {
        let call = web_call(WEB_SEARCH, action.clone());
        let (events, _) = run(&[call, web_result(WEB_SEARCH, wrong)]);
        assert_eq!(done(&events)[0]["action"], action);
    }
}

#[test]
fn test_output_item_tracker_emits_failed_file_search_without_results() {
    for results in [Value::Null, json!([])] {
        let contents = file_search(FILE_SEARCH, "kestrel", "failed", results.clone());
        let (events, _) = run(&contents);
        assert!(!types(&events).contains(&"response.file_search_call.completed"));
        let item = &done(&events)[0];
        assert_eq!(item["status"], "failed");
        assert_eq!(item["results"], results);
    }
}

#[test]
fn test_output_item_tracker_emits_search_result_without_call() {
    let [_, result] = file_search(FILE_SEARCH, "kestrel", "completed", json!([found()]));
    let (events, _) = run(&[result]);
    let expected = file_search_item(FILE_SEARCH, "kestrel", "completed", json!([found()]));
    assert_eq!(done(&events), [expected]);
}

#[test]
fn test_output_item_tracker_flushes_unmatched_search_call_on_close() {
    let [call, _] = file_search(FILE_SEARCH, "kestrel", "completed", Value::Null);
    let (events, _) = run(&[call]);
    let expected = json!({
        "type": "file_search_call", "id": FILE_SEARCH, "status": "incomplete", "queries": ["kestrel"],
    });
    assert_eq!(done(&events), [expected]);
}

#[test]
fn test_pending_search_survives_intermediate_close_and_snapshot_restore() {
    let call = content(json!({
        "type": "search_tool_call", "call_id": FILE_SEARCH, "tool_name": "file_search",
        "arguments": {"queries": []}, "raw_representation": {"queries": ["retained query"]},
    }));
    let mut tracker = Tracker::new("resp_search");
    tracker.add(&call, None, None).unwrap();
    tracker.close(true);
    assert_eq!(tracker.events(), [] as [Value; 0]);

    let mut tracker = tracker.restart().unwrap();
    let result = plain_result(json!({"results": [found()]}));
    tracker.add(&result, None, None).unwrap();
    let expected = file_search_item(FILE_SEARCH, "retained query", "completed", json!([found()]));
    assert_eq!(done(&tracker.events()), [expected]);
    let stored = Value::Object(tracker.stored()).to_string();
    assert!(!stored.contains("_foundry_pending_search_calls"));
}

#[test]
fn test_file_search_uses_persisted_provider_queries_after_raw_item_is_lost() {
    let call = content(json!({
        "type": "search_tool_call", "call_id": FILE_SEARCH, "tool_name": "file_search",
        "arguments": {"queries": []},
    }));
    let mut result = plain_result(json!({"results": []}));
    let kept = json!({"search_queries": ["retained query"]});
    result
        .additional_properties
        .insert("openai".to_owned(), kept);
    let (events, _) = run(&[call, result]);
    assert_eq!(done(&events)[0]["queries"], json!(["retained query"]));
}

#[test]
fn test_duplicate_pending_search_ids_fail_instead_of_overwriting() {
    let [call, _] = file_search(FILE_SEARCH, "kestrel", "completed", Value::Null);
    let mut tracker = Tracker::new("resp_search");
    tracker.add(&call, None, None).unwrap();
    let error = tracker.add(&call, None, None).unwrap_err();
    assert_eq!(error.message(), "Duplicate pending file_search call id.");
}

#[test]
fn test_search_calls_with_the_same_id_do_not_cross_tool_types() {
    let action = json!({"type": "search", "query": "web"});
    let [call, result] = file_search(FILE_SEARCH, "kestrel", "completed", json!([found()]));
    let web = web_call(FILE_SEARCH, action.clone());
    let (events, _) = run(&[call, web, web_result(FILE_SEARCH, action.clone()), result]);
    let items = done(&events);
    assert_eq!(types(&items), ["web_search_call", "file_search_call"]);
    assert_eq!(items[0]["action"], action);
    assert_eq!(items[1]["results"], json!([found()]));
}

#[test]
fn test_pending_search_calls_with_the_same_id_remain_scoped_to_their_producer() {
    let mut tracker = Tracker::new("resp_search");
    for name in ["first", "second"] {
        let [call, _] = file_search(FILE_SEARCH, name, "completed", Value::Null);
        tracker.add(&call, None, Some(name)).unwrap();
    }
    assert_eq!(tracker.events(), [] as [Value; 0]);
    let mut tracker = tracker.restart().unwrap();
    for (name, results) in [("second", json!([found()])), ("first", json!([]))] {
        let result = plain_result(json!({"results": results}));
        tracker.add(&result, None, Some(name)).unwrap();
    }
    let events = tracker.events();
    let expected = [
        (json!("second"), json!([found()])),
        (json!("first"), json!([])),
    ];
    assert_eq!(pairs(&events, "results"), expected);
    let items = done(&events);
    assert_ne!(items[0]["id"], items[1]["id"]);
}

#[test]
fn test_search_result_without_a_matching_producer_does_not_consume_another_call() {
    let [call, _] = file_search(FILE_SEARCH, "first", "completed", Value::Null);
    let result = plain_result(json!({"queries": ["second"], "results": [found()]}));
    let mut tracker = Tracker::new("resp_search");
    tracker.add(&call, None, Some("first")).unwrap();
    tracker.add(&result, None, Some("second")).unwrap();
    tracker.close_all();
    let expected = [
        (json!("second"), json!("completed")),
        (json!("first"), json!("incomplete")),
    ];
    assert_eq!(pairs(&tracker.events(), "status"), expected);
}

#[test]
fn test_output_item_tracker_pairs_parallel_search_calls_and_remaps_invalid_ids() {
    let logs = Logs::start();
    let [first, first_result] = file_search(FILE_SEARCH, "first", "completed", json!([found()]));
    let [second, second_result] = file_search("fs_short", "second", "completed", json!([]));
    let (events, _) = run(&[first, second, second_result, first_result]);
    let expected = [
        (json!("second"), json!([])),
        (json!("first"), json!([found()])),
    ];
    assert_eq!(pairs(&events, "results"), expected);
    let items = done(&events);
    let id = items[0]["id"].as_str().unwrap();
    assert!(id != "fs_short" && id.starts_with("fs_"), "{id}");
    assert_eq!(items[1]["id"], FILE_SEARCH);
    assert!(
        logs.warnings()
            .iter()
            .any(|line| line.contains("Remapping"))
    );
}

/// The model thinks under the id of a search.
fn thinking() -> Content {
    content(json!({"type": "text_reasoning", "id": FILE_SEARCH, "text": "thinking"}))
}

fn assert_other_id(items: &[Value]) {
    assert_eq!(types(items), ["reasoning", "file_search_call"]);
    assert_eq!(items[0]["id"], FILE_SEARCH);
    assert_ne!(items[1]["id"], FILE_SEARCH);
}

#[test]
fn test_output_item_tracker_remaps_search_id_matching_existing_reasoning_item() {
    let logs = Logs::start();
    let [call, result] = file_search(FILE_SEARCH, "kestrel", "completed", Value::Null);
    let (events, tracker) = run(&[thinking(), call, result]);
    assert_other_id(&tracker.items());
    assert_eq!(done(&events)[1]["id"], tracker.items()[1]["id"]);
    assert!(
        logs.warnings()
            .iter()
            .any(|line| line.contains("Remapping"))
    );
}

#[test]
fn test_output_item_tracker_remaps_search_id_matching_restored_output_item() {
    let mut tracker = Tracker::new("resp_search");
    tracker.add(&thinking(), None, None).unwrap();
    tracker.close(true);
    let mut tracker = tracker.restart().unwrap();
    for content in file_search(FILE_SEARCH, "kestrel", "completed", Value::Null) {
        tracker.add(&content, None, None).unwrap();
    }
    tracker.close_all();
    assert_other_id(&tracker.items());
}
