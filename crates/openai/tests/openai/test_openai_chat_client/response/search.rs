//! Searches in the web and in files.

use serde_json::{Value, json};

use crate::answers::{added, contents, done, only, set, to_json, update};

/// The JSON of the call of a search and of its result. `more` is what only one of them has.
fn part(kind: &str, id: &str, tool: &str, status: &str, more: Value) -> Value {
    let mut part = json!({
        "type": kind,
        "call_id": id,
        "tool_name": tool,
        "status": status,
        "additional_properties": {},
    });
    set(&mut part, more);
    part
}

#[test]
fn test_parse_response_from_openai_with_web_search_call() {
    let action = json!({
        "type": "search",
        "query": "current weather in Seattle",
        "queries": ["current weather in Seattle"],
        "sources": [{"title": "Weather", "url": "https://weather.example"}],
    });
    let contents = contents(json!([{
        "type": "web_search_call",
        "id": "ws_123",
        "status": "completed",
        "action": action,
    }]));
    let part = |kind, more| part(kind, "ws_123", "web_search", "completed", more);
    let found: Vec<_> = contents.iter().map(to_json).collect();
    assert_eq!(
        found,
        [
            part("search_tool_call", json!({"arguments": action})),
            part("search_tool_result", json!({"result": {"action": action}})),
        ]
    );
}

#[test]
fn test_parse_response_from_openai_with_file_search_call() {
    let results = json!([{
        "file_id": "file_1",
        "filename": "weather.txt",
        "score": 0.9,
        "text": "Seattle was cloudy.",
    }]);
    let contents = contents(json!([{
        "type": "file_search_call",
        "id": "fs_123",
        "status": "completed",
        "queries": ["weather history"],
        "results": results,
    }]));
    let part = |kind, more| part(kind, "fs_123", "file_search", "completed", more);
    let found: Vec<_> = contents.iter().map(to_json).collect();
    let call = json!({"arguments": {"queries": ["weather history"]}});
    let result = json!({
        "result": {"results": results},
        "additional_properties": {"openai": {"search_queries": ["weather history"]}},
    });
    assert_eq!(
        found,
        [
            part("search_tool_call", call),
            part("search_tool_result", result),
        ]
    );
}

#[test]
fn test_parse_chunk_from_openai_with_web_search_call_added() {
    let action = json!({"type": "search", "query": "weather in Seattle"});
    let update = update(added(&json!({
        "type": "web_search_call",
        "id": "ws_call_123",
        "status": "in_progress",
        "action": action,
    })));
    assert_eq!(
        to_json(only(&update.contents)),
        part(
            "search_tool_call",
            "ws_call_123",
            "web_search",
            "in_progress",
            json!({"arguments": action}),
        )
    );
}

#[test]
fn test_parse_chunk_from_openai_with_file_search_call_done() {
    let results = json!([{"file_id": "file_1", "text": "Seattle was cloudy."}]);
    let update = update(done(&json!({
        "type": "file_search_call",
        "id": "fs_call_123",
        "status": "completed",
        "results": results,
    })));
    assert_eq!(
        to_json(only(&update.contents)),
        part(
            "search_tool_result",
            "fs_call_123",
            "file_search",
            "completed",
            json!({"result": {"results": results}}),
        )
    );
}

#[test]
fn test_parse_chunk_from_openai_ignores_search_progress_events() {
    for tool in ["web_search_call", "file_search_call"] {
        for step in ["in_progress", "searching", "completed"] {
            let event = json!({"type": format!("response.{tool}.{step}"), "item_id": "ws_1"});
            assert!(update(event).contents.is_empty());
        }
    }
}
