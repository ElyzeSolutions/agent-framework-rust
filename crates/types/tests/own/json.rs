//! The JSON form against texts that the Python version wrote.

use agent_framework_types::{
    AgentResponse, ChatResponseUpdate, Content, ContentKind, FunctionCall, Letters, Message,
    ToolOutput, UsageDetails, spaced_json,
};
use serde_json::{Value, json};

/// Each line is the output of `to_dict` of Python 1.29.0.
const PYTHON: &str = r#"
{"type":"text","text":"x","additional_properties":{}}
{"type":"text_reasoning","text":"t","protected_data":"p","id":"r","additional_properties":{}}
{"type":"data","uri":"data:text/plain;base64,YWI=","media_type":"text/plain","additional_properties":{}}
{"type":"function_call","call_id":"c","name":"n","arguments":"{\"a\":1}","informational_only":true,"server_name":"s","hosted":true,"id":"i","additional_properties":{}}
{"type":"function_result","call_id":"c","exception":"FunctionInvocationError","result":"Error","items":[{"type":"text","text":"Error","additional_properties":{}}],"additional_properties":{}}
{"type":"usage","usage_details":{"input_token_count":3},"additional_properties":{}}
{"type":"mcp_server_tool_call","call_id":"c","arguments":{"a":1},"tool_name":"t","server_name":"s","additional_properties":{}}
{"type":"function_approval_request","function_call":{"type":"function_call","call_id":"c","name":"n","hosted":false,"additional_properties":{}},"user_input_request":true,"id":"i","additional_properties":{}}
{"type":"function_approval_response","function_call":{"type":"function_call","call_id":"c","name":"n","hosted":false,"additional_properties":{}},"approved":true,"id":"i","additional_properties":{}}
{"type":"shell_command_output","stdout":"o","exit_code":0,"timed_out":false,"additional_properties":{}}
{"type":"file","anything":{"deep":[1,null]},"additional_properties":{"k":"v"}}
{"type":"mcp_server_tool_result","call_id":"c","output":[{"type":"text","text":"x"},{"type":"text","text":"x","additional_properties":{}},3],"additional_properties":{}}
"#;

#[test]
fn contents_of_python_survive_a_read_and_a_write() {
    for line in PYTHON.lines().filter(|line| !line.is_empty()) {
        let content: Content = serde_json::from_str(line).unwrap();
        let expected: Value = serde_json::from_str(line).unwrap();
        assert_eq!(serde_json::to_value(&content).unwrap(), expected, "{line}");
    }
}

/// Python writes this form with `to_dict(exclude_none=False)`.
#[test]
fn contents_with_nulls_are_the_same_contents() {
    for line in PYTHON.lines().filter(|line| !line.is_empty()) {
        let content: Content = serde_json::from_str(line).unwrap();
        let with_nulls = content.to_json_with_nulls();
        assert!(with_nulls.len() >= 43, "{with_nulls:?}");
        let restored = Content::from_json(with_nulls).unwrap();
        assert_eq!(restored, content, "{line}");
        assert_eq!(restored.to_json(), content.to_json(), "{line}");
    }
}

#[test]
fn an_unknown_field_is_kept() {
    let line =
        json!({"type": "text", "text": "x", "additional_properties": {}, "new_in_2027": [1]});
    let content: Content = serde_json::from_value(line.clone()).unwrap();
    assert_eq!(serde_json::to_value(content).unwrap(), line);
}

#[test]
fn only_a_real_true_approves() {
    for approved in [json!("true"), json!(1), json!(null), json!(false)] {
        let line = json!({"type": "function_approval_response", "id": "i", "approved": approved});
        let content: Content = serde_json::from_value(line).unwrap();
        assert!(!content.as_approval_response().unwrap().approved);
    }
}

#[test]
fn the_error_of_a_tool_stays_in_the_process() {
    let call = FunctionCall {
        exception: Some("password=1".to_owned()),
        ..FunctionCall::new("c", "n", "{}")
    };
    let request = Content::approval_request("i", call);
    let text = serde_json::to_string(&request).unwrap();
    assert!(!text.contains("password"), "{text}");
    assert!(text.contains("FunctionInvocationError"), "{text}");
}

#[test]
fn plain_json_in_an_output_stays_plain() {
    let line = json!({"type": "mcp_server_tool_result", "call_id": "c", "additional_properties": {},
        "output": [{"type": "text", "text": "x"}, {"type": "text", "text": "x", "additional_properties": {}}]});
    let content: Content = serde_json::from_value(line).unwrap();
    let ContentKind::McpResult(result) = &content.kind else {
        panic!("{content:?}")
    };
    let Some(ToolOutput::List(items)) = &result.output else {
        panic!("{result:?}")
    };
    assert!(
        matches!(
            items.as_slice(),
            [ToolOutput::Json(_), ToolOutput::Content(_)]
        ),
        "{items:?}"
    );
}

#[test]
fn messages_and_answers_have_the_form_of_python() {
    let message = Message::user("hi").with_id("m1");
    let line = json!({"type": "message", "role": "user", "message_id": "m1", "additional_properties": {},
        "contents": [{"type": "text", "text": "hi", "additional_properties": {}}]});
    assert_eq!(serde_json::to_value(&message).unwrap(), line);
    assert_eq!(serde_json::from_value::<Message>(line).unwrap(), message);

    let mut answer = AgentResponse::new(vec![message]);
    answer.usage_details = Some(
        UsageDetails::new()
            .with(UsageDetails::INPUT, 3)
            .with("other", None),
    );
    let line = serde_json::to_value(&answer).unwrap();
    assert_eq!(line["type"], "agent_response");
    assert_eq!(
        line["usage_details"],
        json!({"input_token_count": 3, "other": null})
    );
    assert_eq!(
        serde_json::from_value::<AgentResponse>(line).unwrap(),
        answer
    );

    let update = ChatResponseUpdate::text_part("a");
    let line = json!({"type": "chat_response_update", "role": "assistant",
        "contents": [{"type": "text", "text": "a", "additional_properties": {}}]});
    assert_eq!(serde_json::to_value(&update).unwrap(), line);
}

#[test]
fn text_for_the_model_has_the_spaces_of_python() {
    let value = json!({"b": [1, 2.0, null, true], "a": "é\"\u{1f600}"});
    let text = spaced_json(&value, Letters::Ascii, true);
    assert_eq!(
        text,
        r#"{"a": "\u00e9\"\ud83d\ude00", "b": [1, 2.0, null, true]}"#
    );
    let result = Content::function_result("c", json!({"a": "é"}));
    assert_eq!(
        result.as_function_result().unwrap().text(),
        r#"{"a": "\u00e9"}"#
    );
}
