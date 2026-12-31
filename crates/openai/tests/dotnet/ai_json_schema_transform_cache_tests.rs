//! `AIJsonSchemaTransformCacheTests.cs`

use std::sync::Arc;

use agent_framework_core::types::Message;
use agent_framework_core::{ChatRequest, ResponseFormat, Tool};
use serde_json::json;

use crate::requests::{body, client, hello, map, open, with_tools};

#[test]
fn function_schema_returns_expected_results() {
    let tool = Tool::declaration("add", "", json!({"type": "object", "properties": {}}));
    let before = Arc::clone(&tool.spec().parameters);
    let request = ChatRequest::new(vec![Message::user("hi")], with_tools(vec![tool.clone()]));
    let client = client();
    let [first, second] = [0, 1].map(|_| client.prepare(&request).unwrap().to_json().unwrap());
    assert_eq!(
        first["tools"][0]["parameters"]["additionalProperties"],
        false
    );
    assert_eq!(first, second);
    assert!(Arc::ptr_eq(&tool.spec().parameters, &before));
    assert_eq!(*before, json!({"type": "object", "properties": {}}));
}

#[test]
fn chat_response_format_returns_expected_results() {
    let schema = json!({"type": "object", "title": "Person", "properties": {}});
    let typed = {
        let mut options = open(json!({}));
        options.response_format = Some(ResponseFormat::Other(map(schema.clone())));
        options
    };
    for options in [typed, open(json!({"response_format": schema}))] {
        let request = hello(options);
        let before = request.options.clone();
        let first = body(&request);
        assert_eq!(
            first["text"]["format"],
            json!({
                "type": "json_schema",
                "name": "Person",
                "schema": {"type": "object", "properties": {}, "additionalProperties": false},
                "strict": true,
            })
        );
        assert_eq!(body(&request), first);
        assert_eq!(request.options.extra, before.extra);
        assert_eq!(request.options.response_format, before.response_format);
    }
}
