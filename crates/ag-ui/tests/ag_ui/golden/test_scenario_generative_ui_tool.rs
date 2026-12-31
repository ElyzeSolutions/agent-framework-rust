//! A tool that the screen runs.

use agent_framework_ag_ui::AgUiOptions;

use crate::support::*;

async fn chart() -> Value {
    let messages = &user("Show me a chart")["messages"];
    let mut input = in_run("thread-gen-ui-tool", "run-gen-ui-tool", messages);
    input["tools"] = json!([{"type": "function", "function": {
        "name": "render_chart",
        "description": "Render a chart in the UI",
        "parameters": {"type": "object", "properties": {"data": {"type": "array"}}},
    }}]);
    let contents = [called(
        "render_chart",
        "call-chart",
        r#"{"data": [1, 2, 3]}"#,
    )];
    play_stub(&contents, AgUiOptions::new(), &input).await
}

#[tokio::test]
async fn test_declaration_only_tool_golden_sequence() {
    let events = chart().await;
    bookends(&events);
    no_error(&events);
    in_order(
        &events,
        &["TOOL_CALL_START", "TOOL_CALL_ARGS", "TOOL_CALL_END"],
    );
    calls_balanced(&events);
}

#[tokio::test]
async fn test_declaration_only_tool_no_tool_call_result() {
    assert_eq!(of_type(&chart().await, "TOOL_CALL_RESULT"), json!([]));
}

#[tokio::test]
async fn test_declaration_only_tool_text_messages_balanced() {
    texts_balanced(&chart().await);
}

#[tokio::test]
async fn test_declaration_only_tool_messages_snapshot() {
    let messages = messages_in(&chart().await);
    let call = &messages[1]["toolCalls"][0];
    assert_eq!(call["id"], "call-chart", "{messages}");
}
