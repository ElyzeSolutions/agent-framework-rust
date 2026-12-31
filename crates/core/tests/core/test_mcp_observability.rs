//! `test_mcp_observability.py`: the span of a tool names the MCP server of the tool.

use agent_framework_core::telemetry::names;
use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolContext, Values};
use agent_framework_testkit::{Recorder, SpanRecord};
use serde_json::{Value, json};

/// The span of a tool with these properties.
async fn span(switches: &[(&str, &str)], properties: Value) -> SpanRecord {
    let recording = Recorder::start();
    let run = async |_: JsonMap, _| "ok";
    let tool = Tool::with_schema("get_weather", "", json!({"type": "object"}), run);
    let properties: JsonMap = serde_json::from_value(properties).unwrap();
    let tool = tool.change(|spec| spec.additional_properties.extend(properties));
    let context = ToolContext {
        values: Values::new().with(recording.telemetry(switches).unwrap()),
        call_id: "call-1".to_owned(),
        ..ToolContext::default()
    };
    tool.invoke(JsonMap::new(), context).await.unwrap();
    recording.span("execute_tool")
}

#[tokio::test]
async fn test_function_span_attributes_reduce_supplied_server_url_to_origin() {
    let url = "https://user:pw@mcp.example.com:8443/token/private-token/mcp?code=secret";
    for is_sensitive in ["true", "false"] {
        let properties = json!({"_mcp_server_name": "weather", "_mcp_server_url": url});
        let span = span(&[("ENABLE_SENSITIVE_DATA", is_sensitive)], properties).await;
        let get = |name| span.get(name).unwrap();
        assert_eq!(get(names::TOOL_SERVER_NAME), "weather");
        assert_eq!(get(names::TOOL_NAME), "get_weather");
        assert_eq!(get(names::URL_FULL), "https://mcp.example.com:8443");
        assert_eq!(get(names::SERVER_ADDRESS), "mcp.example.com");
        assert_eq!(get(names::SERVER_PORT), "8443");
        let told = format!("{:?}", span.fields);
        for secret in ["private-token", "secret", "user", "pw"] {
            assert!(!told.contains(secret), "{secret}");
        }
    }
}

#[tokio::test]
async fn test_function_span_attributes_omit_malformed_server_url() {
    for url in [
        json!("https://mcp.example.com:99999/mcp"),
        json!("https://[::1/mcp"),
        json!("https://[::1]junk:8443/mcp"),
        json!("https://[fe80::1%25en0\\name]/mcp"),
        json!("https://host with space/mcp"),
        json!("https://host\tname/mcp"),
        json!("https://host\\name/mcp"),
        json!("ftp://host"),
        json!(42),
    ] {
        let properties = json!({"_mcp_server_name": "weather", "_mcp_server_url": url});
        let span = span(&[], properties).await;
        let server = span.get(names::TOOL_SERVER_NAME);
        assert_eq!(server.as_deref(), Some("weather"));
        for name in [names::URL_FULL, names::SERVER_ADDRESS, names::SERVER_PORT] {
            assert_eq!(span.get(name), None, "{url}");
        }
    }
}

#[tokio::test]
async fn test_function_span_attributes_default_port_for_server_url() {
    let span = span(
        &[],
        json!({"_mcp_server_url": "https://mcp.example.com/mcp"}),
    )
    .await;
    let get = |name| span.get(name).unwrap();
    assert_eq!(get(names::URL_FULL), "https://mcp.example.com");
    assert_eq!(get(names::SERVER_ADDRESS), "mcp.example.com");
    assert_eq!(get(names::SERVER_PORT), "443");
}

#[tokio::test]
async fn test_function_span_attributes_omit_server_identity_for_plain_function() {
    let span = span(&[], json!({})).await;
    assert_eq!(span.get(names::TOOL_SERVER_NAME), None);
    assert_eq!(span.get(names::URL_FULL), None);
}
