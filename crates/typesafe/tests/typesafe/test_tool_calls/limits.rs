//! Limits for tools, arguments, values and questions.

use agent_framework_core::{Tool, ToolChoice};
use agent_framework_typesafe::plan::{MOST_ARGUMENTS, MOST_TOOLS, MOST_VALUES};
use serde_json::{Value, json};

use super::{function, plan, refused};

fn many_tools(schema: &Value) -> Vec<Tool> {
    let all = 0..=MOST_TOOLS;
    all.map(|index| function(&format!("tool_{index}"), schema.clone()))
        .collect()
}

fn values(count: usize) -> Vec<String> {
    (0..count).map(|index| format!("value_{index}")).collect()
}

fn list(count: usize) -> Value {
    json!({"type": "array", "items": {"type": "string", "enum": values(count)}})
}

/// The schema fits nowhere, so the error shows that nobody looked at it.
#[test]
fn test_routable_tool_limit_is_enforced_before_compilation() {
    let tools = many_tools(&json!({"type": "string"}));
    refused(&tools, &ToolChoice::AUTO, &["at most"]);
}

#[test]
fn test_routable_tool_limit_is_applied_after_tool_filter() {
    let tools = many_tools(&json!({}));
    for choice in [
        ToolChoice::AUTO.only(["tool_0"]).unwrap(),
        ToolChoice::function("tool_0"),
    ] {
        let plan = plan(&tools, &choice).unwrap().unwrap();
        assert!(plan.tool_names().eq(["tool_0"]));
    }
}

#[test]
fn test_cumulative_question_limit_is_enforced_before_materialization() {
    let schema = json!({
        "type": "object",
        "properties": {"values": list(MOST_VALUES)},
        "required": ["values"],
    });
    let tools = ["one", "two", "three"].map(|name| function(name, schema.clone()));
    let text = "more than 128 internal questions";
    refused(&tools, &ToolChoice::AUTO, &[text]);
    // Two of them have 128 questions, and there is no place for the question which tool the model wants.
    refused(&tools[..2], &ToolChoice::AUTO, &[text]);
    let one = plan(&tools[..1], &ToolChoice::REQUIRED).unwrap().unwrap();
    assert_eq!(one.questions().len(), MOST_VALUES);
}

#[test]
fn test_unsupported_tool_rolls_back_cumulative_question_budget() {
    let expensive = json!({
        "type": "object",
        "properties": {
            "first": list(MOST_VALUES),
            "second": list(MOST_VALUES),
            "unrepresentable": {"type": "string"},
        },
        "required": ["first", "second", "unrepresentable"],
    });
    let tools = [
        function("unsupported", expensive),
        function("valid", json!({})),
    ];
    let plan = plan(&tools, &ToolChoice::AUTO).unwrap().unwrap();
    assert!(plan.tool_names().eq(["valid"]));
}

#[test]
fn test_tool_property_limit_is_enforced_before_compilation() {
    let field = |index| (format!("field_{index}"), json!({"type": "boolean"}));
    let properties: Value = (0..=MOST_ARGUMENTS).map(field).collect();
    let schema = json!({"type": "object", "properties": properties});
    let tools = [function("large", schema)];
    refused(&tools, &ToolChoice::REQUIRED, &["properties"]);
}

#[test]
fn test_enum_value_limit_is_enforced_before_materialization() {
    let value = json!({"type": "string", "enum": values(MOST_VALUES + 1)});
    let schema = json!({"type": "object", "properties": {"value": value}, "required": ["value"]});
    let tools = [function("large_enum", schema)];
    refused(&tools, &ToolChoice::REQUIRED, &["enum defines"]);
}
