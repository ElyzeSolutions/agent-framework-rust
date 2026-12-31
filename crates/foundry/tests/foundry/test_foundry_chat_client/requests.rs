use agent_framework_core::types::{
    Content, ContentKind, ErrorKind, FunctionCall, FunctionResult, Message,
};
use agent_framework_core::{ChatOptions, ChatRequest};
use serde_json::{Value, json};

use crate::foundry::{body_of, client_of, input_of, send};
use crate::requests::{Service, assistant, hello, map, open};

#[test]
fn test_get_response_with_invalid_input() {
    let service = Service::new();
    let request = ChatRequest::new(Vec::<Message>::new(), ChatOptions::default());
    let error = send(&client_of(&service), request).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("Messages are required"));
    assert!(service.requests().is_empty());
}

#[test]
fn test_get_response_does_not_request_encrypted_reasoning_by_default() {
    for store in [None, Some(true), Some(false)] {
        let service = Service::new();
        let options = ChatOptions {
            store,
            ..ChatOptions::default()
        };
        let answer = send(&client_of(&service), hello(options)).unwrap();
        assert_eq!(answer.response_id.as_deref(), Some("resp_test"));
        assert_eq!(service.body().get("include"), None);
    }
    // The rest of the list stays.
    let options = open(json!({"include": ["message.output_text.logprobs"], "store": false}));
    let body = body_of(&hello(options)).unwrap();
    assert_eq!(body["include"], json!(["message.output_text.logprobs"]));
}

#[test]
fn test_get_response_preserves_explicit_encrypted_reasoning_opt_in() {
    let include = json!({"include": ["reasoning.encrypted_content"]});
    for options in [include.clone(), json!({"extra_body": include})] {
        let service = Service::new();
        let answer = send(&client_of(&service), hello(open(options))).unwrap();
        assert_eq!(answer.response_id.as_deref(), Some("resp_test"));
        assert_eq!(service.body()["include"], include["include"]);
    }
}

#[test]
fn test_chat_message_parsing_with_function_calls() {
    let mut call: Content =
        FunctionCall::new("test-call-id", "test_function", r#"{"param": "value"}"#).into();
    call.additional_properties = map(json!({"fc_id": "test-fc-id"}));
    let input = input_of(vec![
        Message::user("Call a function"),
        assistant(vec![call]),
        Message::tool(vec![Content::function_result(
            "test-call-id",
            "Function executed successfully",
        )]),
    ]);
    let expected = json!([
        {
            "type": "message",
            "role": "user",
            "content": [{"type": "input_text", "text": "Call a function"}],
        },
        {
            "call_id": "test-call-id",
            "id": "fc_test-fc-id",
            "type": "function_call",
            "name": "test_function",
            "arguments": r#"{"param": "value"}"#,
        },
        {
            "call_id": "test-call-id",
            "type": "function_call_output",
            "output": "Function executed successfully",
        },
    ]);
    assert_eq!(Value::Array(input.unwrap()), expected);
}

#[test]
fn test_foundry_function_result_list_respects_rich_output_capability() {
    for (output, expected) in [
        (json!([]), ""),
        (json!([{"value": 1}]), r#"[{"value": 1}]"#),
    ] {
        let result = FunctionResult {
            call_id: "test-call-id".into(),
            result: Some(output),
            ..FunctionResult::default()
        };
        let call = FunctionCall::new("test-call-id", "f", "{}").into();
        let messages = vec![assistant(vec![call]), Message::tool(vec![result.into()])];
        assert_eq!(input_of(messages).unwrap()[1]["output"], expected);
    }
}

#[test]
fn test_foundry_computer_result_without_screenshot_is_rejected() {
    let action = json!({"type": "screenshot"});
    let call = Content::computer_call("cu_1", "call_1", vec![action]).unwrap();
    let result = Content::computer_result("call_1", None).unwrap();
    assert!(matches!(result.kind, ContentKind::ComputerResult(_)));
    let messages = vec![assistant(vec![call]), Message::tool(vec![result])];
    let error = input_of(messages).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    let text = "Computer results require a call_id and screenshot";
    assert!(error.message().contains(text), "{error}");
}
