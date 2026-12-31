//! The tools that the model saw in a run.

use agent_framework_core::types::{JsonMap, TOOL_DEFINITIONS};
use agent_framework_core::{ExposedTools, Tool};
use serde_json::{Value, json};

fn tool(name: &str, description: &str, field: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {field: {"type": "string"}}});
    Tool::declaration(name, description, schema)
}

fn written(exposed: &ExposedTools) -> Value {
    let mut properties = JsonMap::new();
    exposed.write_to(&mut properties);
    properties.remove(TOOL_DEFINITIONS).unwrap()
}

#[test]
fn a_run_without_tools_writes_an_empty_object() {
    assert_eq!(written(&ExposedTools::default()), json!({}));
}

#[test]
fn tools_of_all_calls_are_kept_and_tools_of_the_service_are_not() {
    let search = json!({"type": "web_search"}).as_object().unwrap().clone();
    let mut exposed = ExposedTools::default();
    exposed.record(&[tool("a", "first", "x"), Tool::service(search)]);
    exposed.record(&[tool("b", "second", "y")]);
    let schema = |field: &str| json!({"type": "object", "properties": {field: {"type": "string"}}});
    assert_eq!(
        written(&exposed),
        json!({
            "a": {"description": "first", "input_schema": schema("x")},
            "b": {"description": "second", "input_schema": schema("y")},
        })
    );
}

#[test]
fn an_equal_schema_of_another_tool_is_no_change() {
    let mut exposed = ExposedTools::default();
    exposed.record(&[tool("a", "old", "x")]);
    exposed.record(&[tool("a", "new", "x")]);
    let written = written(&exposed);
    assert_eq!(written["a"]["description"], "new");
    assert_eq!(written["a"].get("schema_changed"), None);
}

#[test]
fn a_changed_schema_stays_marked() {
    let mut exposed = ExposedTools::default();
    for field in ["x", "y", "x"] {
        exposed.record(&[tool("a", "", field)]);
    }
    let written = written(&exposed);
    assert_eq!(written["a"]["schema_changed"], json!(true));
    assert_eq!(
        written["a"]["input_schema"]["properties"],
        json!({"x": {"type": "string"}})
    );
}
