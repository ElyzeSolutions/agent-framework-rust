//! A request that the service refused.

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{ChatOptions, ChatRequest, Tool};
use agent_framework_openai::response::{ContentFilterError, ServiceError};
use http::StatusCode;
use serde_json::{Value, json};

use crate::completions::{client_of, send};
use crate::requests::{Service, hello, map, whole, with_tools};

fn refused(error: Value, request: ChatRequest) -> Error {
    let service = Service::with(StatusCode::BAD_REQUEST, &json!({"error": error}));
    let error = send(&client_of(&service), request).unwrap_err();
    assert_eq!(service.requests().len(), 1);
    error
}

#[test]
fn test_content_filter_exception_handling() {
    let cases = [
        (
            "ResponsibleAIPolicyViolation",
            "ResponsibleAIPolicyViolation",
        ),
        ("ContentFiltered", "ContentFiltered"),
        ("FutureContentFilterCode", "Unknown"),
    ];
    for (inner_code, expected) in cases {
        for is_streamed in [false, true] {
            let details = json!({
                "code": "content_filter",
                "message": "Content filter error",
                "innererror": {"code": inner_code},
            });
            let request = hello(ChatOptions::default());
            let request = if is_streamed { request } else { whole(request) };
            let error = refused(details.clone(), request);
            assert_eq!(error.kind(), ErrorKind::ChatClientContentFilter);
            let filter: &ContentFilterError = error.detail().unwrap();
            assert_eq!(filter.code.as_str(), expected);
            let cause: &ServiceError = error.downcast_ref().unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&cause.body).unwrap(),
                details
            );
        }
    }
}

#[test]
fn test_mcp_tool_dict_causes_api_rejection() {
    let tool = Tool::service(map(json!({
        "type": "mcp",
        "server_label": "Microsoft_Learn_MCP",
        "server_url": "https://learn.microsoft.com/api/mcp",
    })));
    let details = json!({"code": "invalid_request", "message": "Invalid tool type: mcp"});
    let error = refused(details, whole(hello(with_tools(vec![tool]))));
    assert_eq!(error.kind(), ErrorKind::ChatClient);
}

#[test]
fn test_exception_message_includes_original_error_details() {
    let text = "Invalid API request format";
    let details = json!({"code": "invalid_request", "message": text});
    let error = refused(details, whole(hello(ChatOptions::default()))).to_string();
    assert!(
        error.contains("service failed to complete the prompt:"),
        "{error}"
    );
    assert!(error.contains(text), "{error}");
}

#[test]
fn test_streaming_exception_handling() {
    let details = json!({"message": "Streaming error"});
    let error = refused(details, hello(ChatOptions::default()));
    assert_eq!(error.kind(), ErrorKind::ChatClient);
}
