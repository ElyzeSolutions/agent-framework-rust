//! The same schema always has the same bytes.

use agent_framework_core::Tool;
use serde_json::{Value, json};

/// Tools of the same schema, written in two orders. A schema arrives as text, so the order is a real one.
fn tools(name: &str, first: &str, second: &str) -> [Tool; 2] {
    [first, second].map(|text| Tool::declaration(name, "", serde_json::from_str(text).unwrap()))
}

fn keys(value: &Value) -> Vec<&str> {
    value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

#[test]
fn test_to_json_schema_spec_canonicalizes_reordered_top_level_keywords() {
    let tools = tools(
        "search",
        r#"{"title": "SearchTool", "type": "object", "description": "Searches items",
            "properties": {"z_query": {"description": "Query string", "type": "string"},
                           "a_limit": {"default": 10, "type": "integer"}},
            "required": ["z_query"]}"#,
        r#"{"description": "Searches items",
            "properties": {"a_limit": {"type": "integer", "default": 10},
                           "z_query": {"type": "string", "description": "Query string"}},
            "type": "object", "required": ["z_query"], "title": "SearchTool"}"#,
    );
    for tool in &tools {
        let spec = tool.to_function_json();
        let parameters = &spec["function"]["parameters"];
        assert_eq!(
            keys(parameters),
            ["description", "properties", "required", "title", "type"]
        );
        assert_eq!(keys(&parameters["properties"]), ["a_limit", "z_query"]);
    }
    let [one, two] = tools.map(|tool| tool.to_function_json().to_string());
    assert_eq!(one, two);
}

#[test]
fn test_to_json_schema_spec_canonicalizes_root_schema_without_properties() {
    let tools = tools(
        "scalar_tool",
        r#"{"description": "A scalar or empty tool schema", "type": "string", "title": "ScalarInput"}"#,
        r#"{"title": "ScalarInput", "description": "A scalar or empty tool schema", "type": "string"}"#,
    );
    for tool in &tools {
        let spec = tool.to_function_json();
        assert_eq!(
            keys(&spec["function"]["parameters"]),
            ["description", "title", "type"]
        );
    }
    let [one, two] = tools.map(|tool| tool.to_function_json().to_string());
    assert_eq!(one, two);
}

#[test]
fn test_to_json_schema_spec_canonicalizes_nested_and_defs_deterministically() {
    let schema = json!({
        "type": "object",
        "$defs": {"ZItem": {"type": "string"}, "AItem": {"type": "integer"}},
        "properties": {
            "metadata": {
                "type": "object",
                "properties": {"tag_z": {"type": "string"}, "tag_a": {"type": "string"}},
            },
        },
    });
    let spec = Tool::declaration("complex_tool", "Complex tool", schema).to_function_json();
    let parameters = &spec["function"]["parameters"];
    assert_eq!(keys(parameters), ["$defs", "properties", "type"]);
    assert_eq!(keys(&parameters["$defs"]), ["AItem", "ZItem"]);
    let metadata = &parameters["properties"]["metadata"];
    assert_eq!(keys(&metadata["properties"]), ["tag_a", "tag_z"]);
}

#[test]
fn test_parameters_canonicalizes_schema_deterministically() {
    let tools = tools(
        "config_tool",
        r#"{"title": "Config", "description": "Provider tool", "type": "object",
            "properties": {"z_param": {"type": "string"}, "a_param": {"type": "integer"}}}"#,
        r#"{"properties": {"a_param": {"type": "integer"}, "z_param": {"type": "string"}},
            "type": "object", "description": "Provider tool", "title": "Config"}"#,
    );
    let wires = tools.map(|tool| {
        let spec = tool.spec();
        assert_eq!(
            keys(&spec.parameters),
            ["description", "properties", "title", "type"]
        );
        assert_eq!(keys(&spec.parameters["properties"]), ["a_param", "z_param"]);
        json!({
            "type": "custom",
            "name": spec.name,
            "description": spec.description,
            "input_schema": *spec.parameters,
        })
        .to_string()
    });
    assert_eq!(wires[0], wires[1]);
}
