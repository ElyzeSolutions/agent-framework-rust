//! Parts of a code interpreter.

use agent_framework_types::{
    ChatResponse, ChatResponseUpdate, CodeInterpreterCall, CodeInterpreterResult, Content,
    ContentKind,
};
use serde_json::json;

use super::{add, replacing, texts, uri, with_properties};

fn call(call_id: &str, inputs: Vec<Content>) -> Content {
    CodeInterpreterCall {
        call_id: Some(call_id.to_owned()),
        inputs: Some(inputs),
        status: None,
    }
    .into()
}

fn result(call_id: &str, outputs: Vec<Content>, status: Option<&str>) -> Content {
    CodeInterpreterResult {
        call_id: Some(call_id.to_owned()),
        outputs: Some(outputs),
        status: status.map(str::to_owned),
    }
    .into()
}

fn items(content: &Content) -> &[Content] {
    match &content.kind {
        ContentKind::CodeInterpreterCall(call) => call.inputs.as_deref().unwrap(),
        ContentKind::CodeInterpreterResult(result) => result.outputs.as_deref().unwrap(),
        other => panic!("{other:?}"),
    }
}

/// The text of the only content after a stream of these contents.
fn joined(contents: Vec<Content>) -> String {
    let updates = contents
        .into_iter()
        .map(|content| ChatResponseUpdate::new(vec![content]));
    let response = ChatResponse::from_updates(updates).unwrap();
    assert_eq!(response.messages[0].contents.len(), 1);
    texts(items(&response.messages[0].contents[0])).concat()
}

#[test]
fn test_code_interpreter_tool_call_content_parses_inputs() {
    let call = call("call-1", vec![Content::text("print('hi')")]);
    assert_eq!(call.type_name(), "code_interpreter_tool_call");
    let ContentKind::CodeInterpreterCall(body) = &call.kind else {
        panic!("{call:?}");
    };
    assert_eq!(body.call_id.as_deref(), Some("call-1"));
    assert_eq!(items(&call), [Content::text("print('hi')")]);
}

#[test]
fn test_code_interpreter_tool_call_stream_concatenates_prefix_deltas() {
    // The first text is the beginning of the second one. Both are deltas.
    let chunks = ["(", "()"].map(|text| call("ci_1", vec![Content::text(text)]));
    assert_eq!(joined(chunks.into()), "(()");
}

#[test]
fn test_code_interpreter_tool_call_stream_concatenates_indent_prefix_deltas() {
    let chunks = ["    ", "    print(i)\n"].map(|text| call("ci_1", vec![Content::text(text)]));
    assert_eq!(joined(chunks.into()), "        print(i)\n");
}

#[test]
fn test_code_interpreter_tool_call_stream_done_replaces_accumulated_deltas() {
    let whole = "import os\nimport sys";
    let chunks = vec![
        call("ci_1", vec![Content::text("import os\n")]),
        replacing(call("ci_1", vec![Content::text(whole)])),
    ];
    assert_eq!(joined(chunks), whole);
}

#[test]
fn test_code_interpreter_tool_result_empty_outputs_then_text() {
    let chunks = vec![
        result("ci_1", Vec::new(), None),
        result("ci_1", vec![Content::text("ok")], None),
    ];
    assert_eq!(joined(chunks), "ok");
}

#[test]
fn test_code_interpreter_tool_result_content_outputs() {
    let outputs = vec![
        Content::text("log output"),
        uri("https://example.com/file.png"),
    ];
    let result = result("call-2", outputs, None);
    assert_eq!(result.type_name(), "code_interpreter_tool_result");
    let ContentKind::CodeInterpreterResult(body) = &result.kind else {
        panic!("{result:?}");
    };
    assert_eq!(body.call_id.as_deref(), Some("call-2"));
    let types: Vec<_> = items(&result).iter().map(Content::type_name).collect();
    assert_eq!(types, ["text", "uri"]);
}

#[test]
fn test_code_interpreter_tool_result_replace_snapshot() {
    let first = with_properties(
        result("ci_1", vec![Content::text("delta")], Some("in_progress")),
        &json!({"openai": {"left": 1, "item_id": "old"}}),
    );
    let replacement = with_properties(
        result(
            "ci_1",
            vec![replacing(Content::text("snapshot"))],
            Some("completed"),
        ),
        &json!({"openai": {"right": 2, "item_id": "new"}}),
    );

    let sum = add(&first, &replacing(replacement));
    assert_eq!(texts(items(&sum)), ["snapshot"]);
    let ContentKind::CodeInterpreterResult(body) = &sum.kind else {
        panic!("{sum:?}");
    };
    assert_eq!(body.status.as_deref(), Some("completed"));
    assert_eq!(
        sum.additional_properties["openai"],
        json!({"left": 1, "right": 2, "item_id": "new"})
    );
}

#[test]
fn test_finalized_response_clears_merge_modes_recursively() {
    let content = replacing(call("ci_1", vec![replacing(Content::text("print('ok')"))]));
    let response = ChatResponse::from_updates([ChatResponseUpdate::new(vec![content])]).unwrap();
    let content = &response.messages[0].contents[0];
    assert_eq!(content.merge_mode, None);
    assert_eq!(items(content)[0].merge_mode, None);
}
