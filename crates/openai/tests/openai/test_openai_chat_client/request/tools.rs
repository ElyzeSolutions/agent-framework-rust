//! Tools of the program, and tools as open JSON.

use agent_framework_core::Tool;
use serde_json::json;

use crate::requests::{body_of, map, one_tool, with_tools};
use agent_framework_openai::request::WebSearch;

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Name {
    name: String,
}

/// Python also takes one tool without a list. In Rust there is always a list.
#[test]
fn test_prepare_tools_for_openai_single_function_tool() {
    let hello = Tool::new("hello", "Say hello.", async |it: Name| it.name);
    let sent = one_tool(hello);
    assert_eq!(sent["type"], "function");
    assert_eq!(sent["name"], "hello");
    assert_eq!(sent["description"], "Say hello.");
    assert_eq!(sent["strict"], false);
    assert_eq!(sent["parameters"]["type"], "object");
    assert_eq!(sent["parameters"]["properties"]["name"]["type"], "string");
}

#[test]
fn test_prepare_tools_for_openai_single_dict_tool() {
    let tool = Tool::service(map(
        json!({"type": "web_search", "search_context_size": "low"}),
    ));
    let sent = one_tool(tool);
    assert_eq!(
        sent,
        json!({"type": "web_search", "search_context_size": "low"})
    );
    let typed = WebSearch {
        search_context_size: Some("low".into()),
        ..WebSearch::default()
    };
    assert_eq!(one_tool(typed), sent);
}

#[test]
fn test_prepare_tools_for_openai_none() {
    assert!(body_of(with_tools(Vec::new())).get("tools").is_none());
}

#[test]
fn test_prepare_tools_for_openai_with_raw_image_generation() {
    let tool = json!({
        "type": "image_generation",
        "size": "1536x1024",
        "quality": "high",
        "output_format": "webp",
        "output_quality": 75,
    });
    assert_eq!(one_tool(Tool::service(map(tool.clone()))), tool);
}

#[test]
fn test_prepare_tools_for_openai_with_raw_image_generation_openai_responses_params() {
    let tool = json!({
        "type": "image_generation",
        "size": "1024x1024",
        "model": "gpt-image-1",
        "input_fidelity": "high",
        "moderation": "strict",
        "output_format": "png",
    });
    assert_eq!(one_tool(Tool::service(map(tool.clone()))), tool);
}

#[test]
fn test_prepare_tools_for_openai_with_raw_image_generation_minimal() {
    let tool = json!({"type": "image_generation"});
    assert_eq!(one_tool(Tool::service(map(tool.clone()))), tool);
}
