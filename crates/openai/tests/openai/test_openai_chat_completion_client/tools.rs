//! Tools of the program, and tools as open JSON.

use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_core::{Tool, ToolChoice};
use agent_framework_openai::completions::web_search;
use serde_json::{Value, json};

use crate::completions::{body_of, builder, tools};
use crate::requests::{hello, map, with_tools};

/// Python also takes an object that is no tool at all. In Rust such a program is not built, so only the open JSON is left.
#[test]
fn test_unsupported_tool_handling() {
    let tool = json!({"type": "function", "name": "test"});
    assert_eq!(tools(vec![Tool::service(map(tool.clone()))]), [tool]);
}

#[test]
fn test_mcp_tool_dict_passed_through_to_chat_api() {
    let tool = json!({
        "type": "mcp",
        "server_label": "Microsoft_Learn_MCP",
        "server_url": "https://learn.microsoft.com/api/mcp",
    });
    assert_eq!(tools(vec![Tool::service(map(tool.clone()))]), [tool]);
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Query {
    query: String,
}

#[test]
fn test_prepare_tools_with_single_function_tool() {
    let tool = Tool::new("test_function", "A test function.", async |it: Query| {
        format!("Result for {}", it.query)
    });
    let [sent] = <[_; 1]>::try_from(tools(vec![tool])).unwrap();
    assert_eq!(sent["type"], "function");
    assert_eq!(sent["function"]["name"], "test_function");
    assert_eq!(sent["function"]["description"], "A test function.");
    let query = &sent["function"]["parameters"]["properties"]["query"];
    assert_eq!(query["type"], "string");
}

fn search() -> Tool {
    web_search(JsonMap::new())
}

#[test]
fn test_prepare_tools_with_web_search_no_location() {
    let body = body_of(with_tools(vec![search()]));
    assert_eq!(body["web_search_options"], json!({}));
    assert!(body.get("tools").is_none());
}

#[test]
fn test_prepare_tools_with_web_search_on_azure_raises() {
    let builder = builder().model("gpt-4o-mini").api_key("test-key");
    let builder = builder.azure_endpoint("https://test.openai.azure.com");
    let client = builder.build().unwrap();
    let error = client.prepare(&hello(with_tools(vec![search()])));
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = "Web search is not supported by the Azure OpenAI Chat Completions API.";
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_prepare_tools_with_web_search_on_openai_allowed() {
    let options = json!({"search_context_size": "low"});
    let body = body_of(with_tools(vec![web_search(map(options.clone()))]));
    assert_eq!(body["web_search_options"], options);
}

/// The choice that the service gets for one tool.
fn choice(choice: ToolChoice) -> Value {
    let schema = json!({"type": "object", "properties": {"location": {"type": "string"}}});
    let mut options = with_tools(vec![Tool::declaration("get_weather", "", schema)]);
    options.tool_choice = Some(choice);
    body_of(options)["tool_choice"].clone()
}

#[test]
fn test_tool_choice_required_with_function_name() {
    let expected = json!({"type": "function", "function": {"name": "get_weather"}});
    assert_eq!(choice(ToolChoice::function("get_weather")), expected);
}

/// Python drops the list. Here another service gets only the allowed tools, and `OpenAI` gets the list in its own field.
fn limited(choice: ToolChoice) -> Value {
    let tool = |name| Tool::declaration(name, "", json!({"type": "object"}));
    let mut options = with_tools(vec![tool("get_weather"), tool("get_time")]);
    options.tool_choice = Some(choice.only(["get_weather"]).unwrap());
    let builder = builder().model("test-model");
    let other = builder.other_service("other", "http://localhost/v1");
    let body = other.build().unwrap().prepare(&hello(options)).unwrap();
    let body = body.to_json().unwrap();
    assert_eq!(body["tools"].as_array().unwrap().len(), 1);
    assert_eq!(body["tools"][0]["function"]["name"], "get_weather");
    body["tool_choice"].clone()
}

#[test]
fn test_tool_choice_allowed_tools_falls_back_to_mode() {
    assert_eq!(limited(ToolChoice::AUTO), "auto");
}

#[test]
fn test_tool_choice_allowed_tools_required_mode_falls_back() {
    assert_eq!(limited(ToolChoice::REQUIRED), "required");
}

#[test]
fn test_tool_choice_auto_dict_without_allowed_tools() {
    assert_eq!(choice(ToolChoice::AUTO), "auto");
}
