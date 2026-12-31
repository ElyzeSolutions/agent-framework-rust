//! Which schemas fit.

use agent_framework_core::ToolChoice;
use serde_json::{Value, json};

use super::{function, left_out, plan, read};
use crate::service::{choice, noul};

/// A tool with one argument that is required.
fn with_argument(name: &str, schema: &Value) -> agent_framework_core::Tool {
    let schema = json!({"type": "object", "properties": {name: schema}, "required": [name]});
    function("the_tool", schema)
}

#[test]
fn test_auto_mode_omits_unsupported_tool() {
    let tools = [with_argument("query", &json!({"type": "string"}))];
    assert!(plan(&tools, &ToolChoice::AUTO).unwrap().is_none());
}

#[test]
fn test_required_name_missing_from_properties_is_rejected() {
    let schema = json!({"type": "object", "properties": {}, "required": ["scope"]});
    left_out(function("broken", schema), &["missing from properties"]);
}

#[test]
fn test_root_schema_constraints_exclude_entire_tool() {
    let schema = json!({
        "type": "object",
        "properties": {"scope": {"type": "string", "enum": ["one", "all"]}},
        "required": ["scope"],
        "allOf": [{"properties": {"scope": {"const": "one"}}}],
    });
    left_out(function("delete_records", schema), &["root-level", "allOf"]);
}

#[test]
fn test_nested_schema_constraints_exclude_entire_tool() {
    let scope = json!({"type": "string", "enum": ["one", "all"], "allOf": [{"const": "one"}]});
    left_out(with_argument("scope", &scope), &["argument", "allOf"]);
    let list = json!({"type": "array", "items": scope});
    left_out(with_argument("scope", &list), &["array item", "allOf"]);
}

#[test]
fn test_schema_composition_sibling_constraints_are_rejected() {
    let one = json!({"type": "string", "enum": ["one"]});
    let any_of = json!([one, {"type": "null"}]);
    for (scope, texts) in [
        (
            json!({"$ref": "#/$defs/scope", "enum": ["one", "all"]}),
            ["$ref sibling", "enum"],
        ),
        (
            json!({"anyOf": any_of, "enum": ["one", "all"]}),
            ["anyOf sibling", "enum"],
        ),
    ] {
        let schema = json!({
            "$defs": {"scope": one},
            "type": "object",
            "properties": {"scope": scope},
            "required": ["scope"],
        });
        left_out(function("delete_records", schema), &texts);
    }
}

#[test]
fn test_unsupported_optional_argument_excludes_entire_tool() {
    let scope = json!({"type": "string", "default": "all"});
    let schema = json!({"type": "object", "properties": {"scope": scope}});
    let text = "optional argument 'scope'";
    left_out(function("delete_records", schema), &[text]);
}

#[test]
fn test_constrained_enum_arrays_are_rejected() {
    for constraint in [
        "minItems",
        "maxItems",
        "uniqueItems",
        "prefixItems",
        "contains",
    ] {
        let items = json!({"type": "string", "enum": ["a", "b"]});
        let list = json!({"type": "array", "items": items, constraint: 1});
        left_out(with_argument("values", &list), &["constraints", constraint]);
    }
}

#[test]
fn test_array_enum_members_must_match_declared_item_type() {
    let list = json!({"type": "array", "items": {"type": "string", "enum": ["safe", 42]}});
    let texts = ["array enum member 42", "string"];
    left_out(with_argument("values", &list), &texts);
}

#[test]
fn test_optional_nullable_enum_and_const_decode_deterministically() {
    let unit = json!([{"enum": ["c", "f"], "type": "string"}, {"type": "null"}]);
    let schema = json!({
        "type": "object",
        "properties": {
            "unit": {"anyOf": unit, "default": null},
            "version": {"const": "v1", "default": "v1", "type": "string"},
        },
    });
    let tools = [function("weather", schema)];
    let plan = plan(&tools, &ToolChoice::function("weather"));
    let plan = plan.unwrap().unwrap();
    let answers = read(json!({
        "__af_tool__.t0.a0.present": noul(0.9),
        "__af_tool__.t0.a0.value": choice("v1"),
        "__af_tool__.t0.a1.present": noul(0.9),
    }));
    let (name, arguments) = plan.read(&answers).unwrap().unwrap();
    assert_eq!(name, "weather");
    let expected = json!({"unit": "f", "version": "v1"});
    assert_eq!(Value::from(arguments), expected);
}

#[test]
fn test_required_nullable_argument_is_unsupported() {
    let value = json!({"anyOf": [{"enum": ["a", "b"], "type": "string"}, {"type": "null"}]});
    left_out(with_argument("value", &value), &["nullable"]);
}
