//! `Harness/ToolApproval/ToolApprovalRuleTests.cs`.

use agent_framework_core::types::JsonMap;
use agent_framework_harness::approval::ToolApprovalRule;
use serde_json::{Value, json};

fn rule(arguments: Option<Value>) -> ToolApprovalRule {
    let rule = ToolApprovalRule::new("tool").unwrap();
    match arguments {
        Some(arguments) => rule.with_arguments(arguments.as_object().unwrap()),
        None => rule,
    }
}

fn again(rule: &ToolApprovalRule) -> ToolApprovalRule {
    serde_json::from_str(&serde_json::to_string(rule).unwrap()).unwrap()
}

#[test]
fn serialize_tool_level_rule_round_trips() {
    let rule = again(&rule(None));
    assert_eq!(rule.tool_name(), "tool");
    assert_eq!(rule.arguments(), None);
}

#[test]
fn serialize_empty_args_rule_round_trips() {
    let rule = again(&rule(Some(json!({}))));
    assert_eq!(
        rule.arguments().map(std::collections::BTreeMap::len),
        Some(0)
    );
}

#[test]
fn serialize_tool_with_args_rule_round_trips() {
    let arguments = json!({"path": "a.txt", "lines": 3, "none": null, "list": [1, "b"]});
    let rule = rule(Some(arguments));
    assert_eq!(again(&rule), rule);
    let texts = rule.arguments().unwrap().iter();
    let texts: Vec<_> = texts
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let expected = [
        ("lines", "3"),
        ("list", r#"[1,"b"]"#),
        ("none", "null"),
        ("path", r#""a.txt""#),
    ];
    assert_eq!(texts, expected);
}

#[test]
fn serialize_uses_json_property_names() {
    let rule = rule(Some(json!({"path": "a"}))).with_server("files");
    let value: JsonMap = serde_json::from_value(serde_json::to_value(&rule).unwrap()).unwrap();
    let expected = json!({
        "type": "tool_approval_rule", "tool_name": "tool",
        "arguments": {"path": "\"a\""}, "server_label": "files",
    });
    assert_eq!(Value::Object(value), expected);
}
