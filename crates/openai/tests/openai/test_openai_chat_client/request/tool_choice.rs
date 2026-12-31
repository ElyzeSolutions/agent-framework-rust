//! Which tools the model may use.

use agent_framework_core::{ChatOptions, Tool, ToolChoice};
use serde_json::{Value, json};

use crate::requests::body_of;

fn sent(choice: ToolChoice, tools: &[&str]) -> Value {
    let schema = json!({"type": "object", "properties": {"text": {"type": "string"}}});
    let tool = |name: &&str| Tool::declaration(*name, "", schema.clone());
    let options = ChatOptions {
        tools: tools.iter().map(tool).collect(),
        tool_choice: Some(choice),
        ..ChatOptions::default()
    };
    body_of(options)["tool_choice"].clone()
}

const BOTH: [&str; 2] = ["get_weather", "search_docs"];

#[test]
fn test_prepare_options_allowed_tools() {
    let choice = sent(ToolChoice::AUTO.only(["get_weather"]).unwrap(), &BOTH);
    let tools = json!([{"type": "function", "name": "get_weather"}]);
    assert_eq!(
        choice,
        json!({"type": "allowed_tools", "mode": "auto", "tools": tools})
    );
}

#[test]
fn test_prepare_options_allowed_tools_multiple() {
    let choice = sent(ToolChoice::AUTO.only(BOTH).unwrap(), &BOTH);
    let tools = BOTH.map(|name| json!({"type": "function", "name": name}));
    assert_eq!(
        choice,
        json!({"type": "allowed_tools", "mode": "auto", "tools": tools})
    );
}

#[test]
fn test_prepare_options_auto_without_allowed_tools() {
    assert_eq!(sent(ToolChoice::AUTO, &["get_weather"]), "auto");
}

#[test]
fn test_prepare_options_allowed_tools_required() {
    let choice = sent(ToolChoice::REQUIRED.only(["search_docs"]).unwrap(), &BOTH);
    let tools = json!([{"type": "function", "name": "search_docs"}]);
    assert_eq!(
        choice,
        json!({"type": "allowed_tools", "mode": "required", "tools": tools})
    );
}

#[test]
fn test_prepare_options_allowed_tools_required_multiple() {
    let choice = sent(ToolChoice::REQUIRED.only(BOTH).unwrap(), &BOTH);
    let tools = BOTH.map(|name| json!({"type": "function", "name": name}));
    assert_eq!(
        choice,
        json!({"type": "allowed_tools", "mode": "required", "tools": tools})
    );
}

#[test]
fn test_prepare_options_required_without_allowed_tools() {
    assert_eq!(sent(ToolChoice::REQUIRED, &["get_weather"]), "required");
}
