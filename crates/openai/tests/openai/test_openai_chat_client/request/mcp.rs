//! Calls of MCP servers that the service made.

use agent_framework_core::types::{Content, McpResult, Message, Raw, ToolOutput};
use serde_json::{Value, json};

use super::reasoning::encrypted;
use crate::requests::{NOTHING, assistant, continued, only, stateless, types};

const CATS: &str = r#"{"q": "cats"}"#;

fn call(id: &str) -> Content {
    Content::mcp_call(id, "api_specs", "search", CATS)
}

fn result(id: &str, text: &str) -> Message {
    Message::tool(vec![Content::mcp_result(id, vec![Content::text(text)])])
}

#[test]
fn test_prepare_messages_strips_mcp_items_under_storage() {
    let messages = [
        assistant(vec![call("mcp_abc123")]),
        result("mcp_abc123", "found 10 cats"),
    ];
    assert_eq!(continued(&messages), NOTHING);
    assert_eq!(types(&stateless(&messages)), ["mcp_call"]);
}

#[test]
fn test_prepare_messages_for_openai_serializes_mcp_server_tool_call_as_mcp_call_input_item() {
    let input = stateless(&[assistant(vec![call("mcp_abc123")])]);
    assert_eq!(
        json!(input),
        json!([{
            "type": "mcp_call",
            "id": "mcp_abc123",
            "server_label": "api_specs",
            "name": "search",
            "arguments": CATS,
        }])
    );
}

#[test]
fn test_prepare_messages_for_openai_serializes_mcp_call_approval_request_id() {
    let own = call("mcp_abc123").with_property("approval_request_id", "mcpr_native");
    let mut raw = call("mcp_abc123");
    raw.raw = Raw::new(json!({"approval_request_id": "mcpr_raw"}));
    for (content, expected) in [
        (own, json!("mcpr_native")),
        (raw, json!("mcpr_raw")),
        (call("mcp_abc123"), Value::Null),
    ] {
        let input = stateless(&[assistant(vec![content])]);
        assert_eq!(types(&input), ["mcp_call"]);
        assert_eq!(input[0]["approval_request_id"], expected);
    }
}

#[test]
fn test_prepare_messages_for_openai_coalesces_mcp_call_and_result_into_single_item() {
    let input = stateless(&[
        assistant(vec![call("mcp_abc123")]),
        result("mcp_abc123", "found 10 cats"),
    ]);
    assert_eq!(types(&input), ["mcp_call"]);
    assert_eq!(input[0]["id"], "mcp_abc123");
    assert_eq!(input[0]["arguments"], CATS);
    assert_eq!(input[0]["output"], "found 10 cats");
}

#[test]
fn test_prepare_messages_for_openai_replays_completed_reasoning_bound_mcp_call() {
    let input = stateless(&[
        assistant(vec![
            encrypted("rs_abc123", "Need the MCP server."),
            call("mcp_abc123"),
        ]),
        result("mcp_abc123", "found 10 cats"),
    ]);
    assert_eq!(
        json!(input),
        json!([
            {
                "type": "reasoning",
                "id": "rs_abc123",
                "summary": [{"type": "summary_text", "text": "Need the MCP server."}],
                "encrypted_content": "encrypted-reasoning",
            },
            {
                "type": "mcp_call",
                "id": "mcp_abc123",
                "server_label": "api_specs",
                "name": "search",
                "arguments": CATS,
                "output": "found 10 cats",
            },
        ])
    );
}

#[test]
fn test_prepare_messages_for_openai_replays_active_mcp_call_across_reasoning_messages() {
    let input = stateless(&[
        assistant(vec![encrypted("rs_abc123", "Need a tool call.")]),
        assistant(vec![call("mcp_abc123")]),
    ]);
    assert_eq!(types(&input), ["reasoning", "mcp_call"]);
    assert_eq!(input[1]["id"], "mcp_abc123");
    assert!(input[1].get("output").is_none());
}

#[test]
fn test_prepare_messages_for_openai_replays_all_mcp_calls_for_one_reasoning_item() {
    let input = stateless(&[
        assistant(vec![
            encrypted("rs_abc123", "Search both indexes."),
            call("mcp_dogs"),
            call("mcp_cats"),
        ]),
        result("mcp_dogs", "found 5 dogs"),
    ]);
    let calls = only(&input, "mcp_call");
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["id"], "mcp_dogs");
    assert_eq!(calls[0]["output"], "found 5 dogs");
    assert_eq!(calls[1]["id"], "mcp_cats");
    assert!(calls[1].get("output").is_none());
}

#[test]
fn test_prepare_messages_for_openai_drops_orphan_mcp_server_tool_result() {
    assert_eq!(
        stateless(&[result("mcp_orphan_id", "dangling output")]),
        NOTHING
    );
}

/// The output of a call whose result is this JSON.
fn output(json: Value) -> String {
    let body = McpResult {
        call_id: "mcp_1".into(),
        output: Some(ToolOutput::from(json)),
    };
    let input = stateless(&[
        assistant(vec![call("mcp_1")]),
        Message::tool(vec![body.into()]),
    ]);
    input[0]["output"].as_str().unwrap().to_owned()
}

#[test]
fn test_stringify_mcp_output_extracts_text_from_dict_entries() {
    let text = output(json!([{"type": "text", "text": "found 10 cats"}]));
    assert_eq!(text, "found 10 cats");
}

#[test]
fn test_stringify_mcp_output_falls_back_to_json_for_non_text_dict_entries() {
    let image = json!({"type": "image", "url": "https://example.com/x"});
    let read: Value = serde_json::from_str(&output(json!([image]))).unwrap();
    assert_eq!(read, image);
}
