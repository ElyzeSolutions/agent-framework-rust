use agent_framework_ag_ui::{
    protocol_role, read_object, state_of_arguments, tools_from_json, tools_to_json,
};
use agent_framework_core::types::{Content, ContentKind};
use agent_framework_core::{Tool, ToolRunner};

use super::support::*;

/// A tool that the server runs.
fn local(name: &str, description: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {"x": {"type": "integer"}}});
    Tool::with_schema(name, description, schema, async |_: Value, _| "result")
}

#[test]
fn test_function_call_hosted_flag_is_authoritative() {
    let hosted = |value: Value| match Content::from_json(object(&value)).expect("a call").kind {
        ContentKind::FunctionCall(call) => call.hosted,
        _ => panic!("not a call"),
    };
    assert!(!hosted(json!({
        "type": "function_call", "call_id": "local", "name": "local_tool", "hosted": false,
        "server_name": "descriptive-boundary",
    })));
    assert!(hosted(
        json!({"type": "function_call", "call_id": "hosted", "name": "hosted_tool", "hosted": true})
    ));
}

#[test]
fn test_merge_state() {
    let current = json!({"a": 1, "b": 2});
    let update = json!({"b": 3, "c": 4});
    let result = merge_state(&current, &update);
    assert_eq!(result["a"], 1);
    assert_eq!(result["b"], 3);
    assert_eq!(result["c"], 4);
}

#[test]
fn test_merge_state_empty_update() {
    let current = json!({"x": 10, "y": 20});
    let update = json!({});
    let result = merge_state(&current, &update);
    assert_eq!(result, current);
}

#[test]
fn test_merge_state_empty_current() {
    let current = json!({});
    let update = json!({"a": 1, "b": 2});
    let result = merge_state(&current, &update);
    assert_eq!(result, update);
}

#[test]
fn test_merge_state_deep_copy() {
    let current = json!({"recipe": {"name": "Cake", "ingredients": ["flour", "sugar"]}});
    let update = json!({"other": "value"});
    let mut result = merge_state(&current, &update);
    push(&mut result["recipe"]["ingredients"], json!("eggs"));
    assert!(!has(&current["recipe"]["ingredients"], "eggs"));
    assert_eq!(current["recipe"]["ingredients"], json!(["flour", "sugar"]));
    assert_eq!(
        result["recipe"]["ingredients"],
        json!(["flour", "sugar", "eggs"])
    );
}

#[test]
fn test_convert_tools_to_agui_format_with_tool() {
    let result = tools_to_json(&[local("test_func", "Test function.")]);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0]["name"], "test_func");
    assert_eq!(result[0]["description"], "Test function.");
    assert!(has(&result[0]["parameters"], "properties"));
}

#[test]
fn test_convert_tools_to_agui_format_with_none() {
    assert_eq!(tools_to_json(&[]), Vec::<Value>::new());
}

#[test]
fn test_convert_tools_to_agui_format_with_single_tool() {
    let result = tools_to_json(&[local("single_tool", "Single tool.")]);
    assert_eq!(result.len(), 1);
    assert_eq!(result[0]["name"], "single_tool");
}

#[test]
fn test_convert_tools_to_agui_format_with_multiple_tools() {
    let result = tools_to_json(&[local("tool1", "Tool 1."), local("tool2", "Tool 2.")]);
    assert_eq!(result.len(), 2);
    assert_eq!(result[0]["name"], "tool1");
    assert_eq!(result[1]["name"], "tool2");
}

#[test]
fn test_safe_json_parse_with_dict() {
    let input_dict = json!({"key": "value"});
    let result = read_object(&input_dict);
    assert_eq!(result, Some(object(&input_dict)));
}

#[test]
fn test_safe_json_parse_with_json_string() {
    let result = read_object(&json!("{\"key\": \"value\"}"));
    assert_eq!(result, Some(object(&json!({"key": "value"}))));
}

#[test]
fn test_safe_json_parse_with_invalid_json() {
    let result = read_object(&json!("not json"));
    assert!(result.is_none());
}

#[test]
fn test_safe_json_parse_with_non_dict_json() {
    let result = read_object(&json!("[1, 2, 3]"));
    assert!(result.is_none());
}

#[test]
fn test_safe_json_parse_with_none() {
    let result = read_object(&Value::Null);
    assert!(result.is_none());
}

#[test]
fn test_normalize_agui_role_developer() {
    assert_eq!(protocol_role(Some(&json!("developer"))), "system");
}

#[test]
fn test_normalize_agui_role_valid() {
    for role in ["user", "assistant", "system", "tool", "reasoning"] {
        assert_eq!(protocol_role(Some(&json!(role))), role);
    }
}

#[test]
fn test_normalize_agui_role_invalid() {
    assert_eq!(protocol_role(Some(&json!("invalid"))), "user");
    assert_eq!(protocol_role(Some(&json!(123))), "user");
}

#[test]
fn test_extract_state_from_tool_args() {
    let state = |arguments: Value, name: &str| state_of_arguments(arguments.as_object()?, name);
    assert_eq!(state(json!({"key": "value"}), "key"), Some("value".into()));
    let args = json!({"a": 1, "b": 2});
    assert_eq!(state(args.clone(), "*"), Some(args));
    assert!(state(json!({"other": "value"}), "key").is_none());
    assert!(state(Value::Null, "key").is_none());
}

#[test]
fn test_convert_agui_tools_to_agent_framework() {
    let agui_tools = json!([{
        "name": "test_tool",
        "description": "A test tool",
        "parameters": {"type": "object", "properties": {"arg": {"type": "string"}}},
    }]);
    let result = tools_from_json(&objects(&agui_tools));
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].name(), "test_tool");
    assert_eq!(result[0].spec().description, "A test tool");
    assert!(matches!(result[0].runner(), ToolRunner::Host));
}

#[test]
fn test_convert_agui_tools_to_agent_framework_none() {
    assert!(tools_from_json(&[]).is_empty());
}

#[test]
fn test_convert_agui_tools_to_agent_framework_empty() {
    assert!(tools_from_json(&objects(&json!([]))).is_empty());
}
