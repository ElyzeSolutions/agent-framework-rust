//! `tests/hosting_mcp/test_conversion.py`

use std::slice::from_ref;

use agent_framework_core::types::{
    AgentResponse, Content, ContentKind, FunctionCall, JsonMap, MediaContent, Message, Role,
};
use agent_framework_hosting_mcp::{mcp_from_messages, mcp_from_run, mcp_to_run};
use serde_json::{Value, json};

fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

/// The content of a result as the caller gets it.
fn sent(messages: &[Message]) -> Value {
    serde_json::to_value(mcp_from_messages(messages).unwrap()).unwrap()
}

fn refused(messages: &[Message]) -> String {
    mcp_from_messages(messages).unwrap_err().to_string()
}

fn data(uri: &str) -> Message {
    let media = MediaContent {
        uri: uri.into(),
        media_type: Some("application/octet-stream".into()),
        ..MediaContent::default()
    };
    let mut content = Content::text("");
    content.kind = ContentKind::Data(media);
    assistant(vec![content])
}

#[test]
fn test_mcp_to_run_converts_selected_argument() {
    let arguments = json!({
        "prompt": "hello",
        "temperature": 0.2,
        "max_tokens": 100,
        "tenant": "example",
    });
    let arguments = arguments.as_object().unwrap();
    let options = ["temperature", "max_tokens", "top_p"];

    let run = mcp_to_run(Some(arguments), "prompt", options).unwrap();

    assert_eq!(run.input.len(), 1);
    assert_eq!(run.input[0].role, Role::USER);
    assert_eq!(run.input[0].text(), "hello");
    assert_eq!(run.input[0].raw.get::<JsonMap>(), Some(arguments));
    assert_eq!(run.options.temperature, Some(0.2));
    assert_eq!(run.options.max_tokens, Some(100));
    assert_eq!(run.options.top_p, None);
    assert!(run.options.extra.is_empty());
}

#[test]
fn test_mcp_to_run_rejects_missing_argument() {
    for arguments in [None, Some(&JsonMap::new())] {
        let error = mcp_to_run(arguments, "task", []).err().unwrap();
        assert!(error.message.contains("'task' string"), "{error}");
    }
}

#[test]
fn test_mcp_to_run_rejects_non_string_argument() {
    let arguments = json!({"task": 42});
    let error = mcp_to_run(arguments.as_object(), "task", []).err().unwrap();
    assert!(error.message.contains("'task' must be a string"), "{error}");
}

#[test]
fn test_mcp_from_run_converts_final_response() {
    let contents = vec![
        Content::text("hello").with_property("source", "agent"),
        Content::uri("https://example.com/image.png", Some("image/png")).unwrap(),
        Content::data(b"image", "image/png").with_property("source", "image"),
        Content::data(b"audio", "audio/wav"),
        Content::data(b"bytes", "application/octet-stream"),
    ];
    let answer = AgentResponse::new(vec![Message::user("omit me"), assistant(contents)]);

    let blocks = serde_json::to_value(mcp_from_run(&answer).unwrap()).unwrap();

    let expected = json!([
        {"type": "text", "text": "hello", "_meta": {"source": "agent"}},
        {
            "type": "resource_link",
            "uri": "https://example.com/image.png",
            "name": "image.png",
            "mimeType": "image/png",
        },
        {
            "type": "image",
            "data": "aW1hZ2U=",
            "mimeType": "image/png",
            "_meta": {"source": "image"},
        },
        {"type": "audio", "data": "YXVkaW8=", "mimeType": "audio/wav"},
        {
            "type": "resource",
            "resource": {
                "uri": "af://binary",
                "blob": "Ynl0ZXM=",
                "mimeType": "application/octet-stream",
            },
        },
    ]);
    assert_eq!(blocks, expected);
}

#[test]
fn test_mcp_from_run_uses_app_owned_binary_resource_uri() {
    let file = Content::data(b"document", "application/pdf");
    let file = file.with_property("uri", "af://documents/report");

    let blocks = sent(&[assistant(vec![file])]);

    assert_eq!(blocks.as_array().unwrap().len(), 1);
    assert_eq!(blocks[0]["type"], "resource");
    assert_eq!(blocks[0]["resource"]["uri"], "af://documents/report");
}

#[test]
fn test_mcp_from_run_preserves_empty_text() {
    let blocks = sent(&[assistant(vec![Content::text("")])]);
    assert_eq!(blocks, json!([{"type": "text", "text": ""}]));
}

#[test]
fn test_mcp_from_run_omits_content_not_supported_in_tool_results() {
    let mut result = Content::function_result("call-1", "Error: Function failed.");
    if let ContentKind::FunctionResult(result) = &mut result.kind {
        result.exception = Some("test-token-value at /srv/private/tool.py".into());
    }
    let contents = vec![
        Content::function_call("call-1", "get_weather", "{}"),
        result,
        Content::text("hello"),
    ];

    let blocks = sent(&[assistant(contents)]);

    assert_eq!(blocks, json!([{"type": "text", "text": "hello"}]));
}

#[test]
fn test_mcp_from_run_omits_user_messages() {
    let answer = AgentResponse::new(vec![Message::user("omit me")]);
    let rest = mcp_from_run(&answer).unwrap();
    assert!(rest.is_empty(), "{rest:?}");
}

#[test]
fn test_mcp_from_run_rejects_user_input_requests() {
    let asks = |mut content: Content| {
        content.user_input_request = true;
        content
    };
    let call = FunctionCall::new("call-1", "gated", "{}");
    let requests = [
        Content::approval_request("call-1", call),
        asks(Content::function_call("call-1", "gated", "{}")),
        Content::consent_request("https://example.com/consent"),
        asks(Content::text("Input required")),
    ];
    for request in requests {
        let with_text = vec![Content::text("Waiting for input"), request.clone()];
        for contents in [vec![request], with_text] {
            let message = assistant(contents);
            assert!(refused(from_ref(&message)).contains("requires external input"));
            let answer = AgentResponse::new(vec![message]);
            let error = mcp_from_run(&answer).unwrap_err().to_string();
            assert!(error.contains("requires external input"), "{error}");
        }
    }
}

#[test]
fn test_mcp_from_run_rejects_user_input_requests_before_role_filtering() {
    for role in [Role::USER, Role::TOOL] {
        let request = Content::consent_request("https://example.com/consent");
        let error = refused(&[Message::new(role, vec![request])]);
        assert!(error.contains("requires external input"), "{error}");
    }
}

#[test]
fn test_mcp_from_run_rejects_invalid_data_uri() {
    let error = refused(&[data("not-a-data-uri")]);
    assert!(error.contains("base64 data URI"), "{error}");
}

#[test]
fn test_mcp_from_run_rejects_invalid_base64_data() {
    let error = refused(&[data(
        "data:application/octet-stream;base64,not valid base64",
    )]);
    assert!(error.contains("invalid base64"), "{error}");
}
