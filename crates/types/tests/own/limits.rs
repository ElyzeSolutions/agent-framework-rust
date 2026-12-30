//! Errors that must stay inside, and contents that are large.

use std::time::{Duration, Instant};

use agent_framework_types::{Content, ContentKind, JsonMap, Message, OtherContent, ToolOutput};
use serde_json::{Value, from_value, json, to_value};

/// A type or a field that this version does not know must not open a way out for the text of an error.
#[test]
fn an_error_stays_inside_in_each_type() {
    let failed = json!({"type": "function_result", "call_id": "c", "exception": "secret"});
    for line in [
        json!({"type": "new_tool_result", "exception": "secret"}),
        json!({"type": "new_tool_result", "items": [failed], "inputs": [failed], "outputs": [failed]}),
        json!({"type": "new_tool_result", "function_call": {"type": "function_call", "exception": "secret"}}),
        json!({"type": "text", "text": "x", "exception": "secret", "items": [failed]}),
        json!({"type": "mcp_server_tool_result", "call_id": "c", "exception": "secret"}),
    ] {
        let content: Content = from_value(line).unwrap();
        for text in [
            serde_json::to_string(&content).unwrap(),
            Value::Object(content.to_json_with_nulls()).to_string(),
        ] {
            assert!(!text.contains("secret"), "{text}");
            assert!(text.contains("FunctionInvocationError"), "{text}");
        }
    }

    let fields = JsonMap::from_iter([("exception".to_owned(), json!("secret"))]);
    let type_name = "new_tool_result".to_owned();
    let content = Content::from(OtherContent { type_name, fields });
    assert_eq!(content.to_json()["exception"], "FunctionInvocationError");
    let ContentKind::Other(other) = &content.kind else {
        panic!("{content:?}")
    };
    assert_eq!(other.fields["exception"], "secret");
}

/// JSON of a tool can use the same names. It is not ours, so it does not change.
#[test]
fn an_exception_in_the_json_of_a_tool_is_kept() {
    let line = json!({"type": "mcp_server_tool_result", "call_id": "c", "additional_properties": {"exception": "e"},
        "output": [{"exception": "e"}, {"type": "function_result", "call_id": "c", "exception": "e", "additional_properties": {}}]});
    let content: Content = from_value(line.clone()).unwrap();
    assert_eq!(to_value(content).unwrap(), line);
}

/// A time that grows with the square of the size would need minutes here.
#[test]
fn large_and_deep_contents_are_read_and_written_fast() {
    let start = Instant::now();
    let texts: Vec<_> = (0..100_000).map(|n| Content::text(n.to_string())).collect();
    let mut message = Message::tool(vec![Content::mcp_result("c", texts.clone())]);
    message.contents.extend(texts);
    let restored: Message = from_value(to_value(&message).unwrap()).unwrap();
    assert_eq!(restored, message);

    let mut deep = Content::text("x");
    for _ in 0..60 {
        deep = Content::mcp_result("c", ToolOutput::List(vec![deep.into()]));
    }
    for json in [deep.to_json(), deep.to_json_with_nulls()] {
        assert_eq!(Content::from_json(json).unwrap(), deep);
    }
    assert!(start.elapsed() < Duration::from_secs(30));
}
