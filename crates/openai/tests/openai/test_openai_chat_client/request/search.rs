//! Searches of the service go back as one item for each search.

use std::sync::Arc;

use agent_framework_core::types::{Content, ErrorKind, Message, Raw};
use agent_framework_core::{ChatOptions, ChatRequest};
use agent_framework_openai::request::RequestBody;
use serde_json::{Value, json};

use super::reasoning::plain;
use crate::requests::{assistant, client, continued, map, open, stateless, types, write};

pub(super) const TOOLS: [&str; 2] = ["file_search", "web_search"];

/// What a search for this text did.
pub(super) fn action() -> Value {
    json!({"type": "search", "query": "kestrel"})
}

pub(super) fn call(tool: &str, arguments: Value) -> Content {
    Content::search_call("search_1", tool, map(arguments))
}

pub(super) fn result(tool: &str, result: Value) -> Content {
    Content::search_result("search_1", tool, result)
}

/// Saves a content and reads it again. The item of the service is gone then.
fn saved(content: &Content) -> Content {
    Content::from_json(content.to_json()).unwrap()
}

fn with_raw(mut content: Content, raw: Value) -> Content {
    content.raw = Raw::new(raw);
    content
}

fn refused(contents: Vec<Content>, reason: &str) {
    let error = write(&[assistant(contents)], ChatOptions::default()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains(reason), "{error}");
}

#[test]
fn test_native_search_history_replays_as_one_provider_item_after_serialization() {
    let found =
        json!([{"file_id": "file_1", "filename": "notes.txt", "score": 0.9, "text": "Result"}]);
    let source = json!({"type": "url", "url": "https://x.test"});
    let web = json!({"type": "search", "query": "complete query", "sources": [source]});
    let queries = json!({"search_queries": ["complete query"]});
    for (tool, asked, answer, fields) in [
        (
            "file_search",
            json!({"queries": []}),
            result("file_search", json!({"results": found})).with_property("openai", queries),
            json!({"queries": ["complete query"], "results": found}),
        ),
        (
            "web_search",
            json!({"type": "search"}),
            result("web_search", json!({"action": web})),
            json!({"action": web}),
        ),
    ] {
        let kind = format!("{tool}_call");
        let mut expected = json!({"type": kind, "id": "search_1", "status": "completed"});
        expected.as_object_mut().unwrap().extend(map(fields));
        let messages = [
            assistant(vec![Content::text("before"), saved(&call(tool, asked))]),
            assistant(vec![saved(&answer), Content::text("after")]),
        ];
        let input = stateless(&messages);
        assert_eq!(types(&input), ["message", &kind, "message"]);
        assert_eq!(input[1], expected);
        assert_eq!(types(&continued(&messages)), ["message", "message"]);
    }
}

#[test]
fn test_native_search_result_alone_retains_queries_after_serialization() {
    let queries = json!({"search_queries": ["kestrel"]});
    let found = result("file_search", json!({"results": []})).with_property("openai", queries);
    assert_eq!(
        json!(stateless(&[assistant(vec![saved(&found)])])),
        json!([{
            "type": "file_search_call",
            "id": "search_1",
            "status": "completed",
            "queries": ["kestrel"],
            "results": [],
        }])
    );
}

#[test]
fn test_native_search_replay_preserves_call_queries_when_result_metadata_is_empty() {
    for queries in [json!(["known query"]), json!([])] {
        let asked = call("file_search", json!({"queries": queries}));
        let found = result("file_search", json!({"results": []}))
            .with_property("openai", json!({"search_queries": []}));
        let input = stateless(&[assistant(vec![asked, found])]);
        assert_eq!(input[0]["queries"], queries);
    }
}

#[test]
fn test_stateless_web_search_replay_omits_item_without_a_valid_action() {
    let no_object = Content::search_call("search_1", "web_search", "");
    for asked in [call("web_search", json!({})), no_object] {
        let messages = [assistant(vec![
            plain("rs_missing", "reasoning"),
            asked,
            result("web_search", json!({"action": {}})),
            Content::text("answer"),
        ])];
        let before = messages.clone();
        let input = stateless(&messages);
        assert_eq!(types(&input), ["message"]);
        assert_eq!(input[0]["content"][0]["text"], "answer");
        assert_eq!(messages, before);
    }
}

#[test]
fn test_stateless_web_search_replay_uses_valid_call_action_when_result_action_is_invalid() {
    let input = stateless(&[assistant(vec![
        call("web_search", action()),
        result("web_search", json!({"action": {"type": "invalid"}})),
    ])]);
    assert_eq!(json!(input), json!([web_item()]));
}

fn web_item() -> Value {
    json!({
        "type": "web_search_call",
        "id": "search_1",
        "status": "completed",
        "action": action(),
    })
}

#[test]
fn test_stateless_web_search_replay_falls_back_from_malformed_arguments() {
    let broken = Content::search_call("search_1", "web_search", "{");
    let raw = with_raw(broken.clone(), json!({"action": action()}));
    for (asked, answer) in [
        (broken, json!({"action": action()})),
        (raw, json!({"action": {}})),
    ] {
        let input = stateless(&[assistant(vec![asked, result("web_search", answer)])]);
        assert_eq!(json!(input), json!([web_item()]));
    }
}

/// Python counts how often it converts the item. Here the item is JSON already, so the test looks at the only copy of it.
#[test]
fn test_stateless_search_replay_serializes_shared_provider_item_once() {
    for tool in TOOLS {
        let (asked, answer) = if tool == "file_search" {
            (json!({"queries": ["kestrel"]}), json!({"results": []}))
        } else {
            (action(), json!({"action": action()}))
        };
        let mut raw = json!({
            "type": format!("{tool}_call"),
            "id": "search_1",
            "status": "completed",
        });
        raw.as_object_mut().unwrap().extend(map(answer.clone()));
        let item = Arc::new(raw.clone());
        let shared = |mut content: Content| {
            content.raw = Raw::shared(Arc::<Value>::clone(&item));
            content
        };
        let contents = vec![shared(call(tool, asked)), shared(result(tool, answer))];
        if tool == "file_search" {
            raw["queries"] = json!(["kestrel"]);
        }
        assert_eq!(json!(stateless(&[assistant(contents)])), json!([raw]));
    }
}

#[test]
fn test_stateless_file_search_replay_rejects_malformed_arguments_even_with_valid_result() {
    let asked = Content::search_call("search_1", "file_search", "{");
    let found = result(
        "file_search",
        json!({"queries": ["kestrel"], "results": []}),
    );
    refused(vec![asked, found], "arguments must be a JSON object");
}

#[test]
fn test_native_search_replay_rejects_missing_queries_and_ambiguous_calls() {
    let incomplete = call("file_search", json!({}));
    refused(vec![incomplete], "requires the original queries");
    let asked = call("file_search", json!({"queries": ["x"]}));
    let twice = vec![asked.clone(), asked];
    refused(twice, "duplicate file_search call ID");
}

#[test]
fn test_native_search_is_not_replayed_with_service_continuation() {
    let asked = call("file_search", json!({"queries": ["x"]}));
    let found = result("file_search", json!({"results": []}));
    let messages = vec![assistant(vec![asked, found]), Message::user("next")];
    for continuation in [
        json!({"previous_response_id": "resp_1"}),
        json!({"conversation": "conv_1"}),
        json!({"conversation": {"id": "conv_1"}}),
    ] {
        let request = ChatRequest::new(messages.clone(), open(continuation.clone()));
        let RequestBody { fields, input, .. } = client().prepare(&request).unwrap();
        assert_eq!(input.len(), 1);
        assert_eq!(input[0]["role"], "user");
        assert!(fields.get("include").is_none());
        for (key, value) in map(continuation) {
            assert_eq!(fields[&key], value);
        }
    }
}
