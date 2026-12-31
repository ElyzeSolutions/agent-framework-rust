//! Schemas from outside, for example of an MCP server, become Python text.

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use agent_framework_monty::parts::type_stubs;
use serde_json::{Value, json};

fn stubs(name: &str, schema: Value) -> String {
    type_stubs(
        &[Tool::with_schema(name, "", schema, |_: JsonMap, _| async {
            ""
        })],
    )
}

#[test]
fn a_name_cannot_add_code() {
    let schema = json!({
        "type": "object",
        "properties": {
            "x: int): pass\nimport os\ndef f(y": {"type": "string"},
            "class": {"type": "string"},
            "good": {"type": "string"},
        },
    });
    let text = stubs("fine", schema.clone());
    assert!(text.contains("async def fine(*, good: str = ..., **kwargs: Any) -> Any:"));
    assert!(!text.contains("import os"));
    for name in ["get-weather", "import", "1st", "é", "a b"] {
        let text = stubs(name, schema.clone());
        assert_eq!(text.matches("async def").count(), 1, "{text}");
    }
}

#[test]
fn a_schema_that_names_itself_comes_to_an_end() {
    let schema = json!({
        "type": "object",
        "properties": {
            "tree": {"$ref": "#/$defs/Tree"},
            "loop": {"$ref": "#/$defs/Loop"},
            "away": {"$ref": "https://example.com/schema"},
        },
        "$defs": {
            "Tree": {"type": "array", "items": {"$ref": "#/$defs/Tree"}},
            "Loop": {"anyOf": [{"$ref": "#/$defs/Loop"}, {"$ref": "#/$defs/Loop"}]},
        },
    });
    let text = stubs("walk", schema);
    assert!(text.contains("tree: list[list["));
    assert!(text.contains("loop: Any = ..."));
    assert!(text.contains("away: Any = ..."));
    assert!(text.len() < 2000);
}

#[test]
fn a_small_schema_cannot_become_a_large_text() {
    let list = json!({"type": "array", "items": {"$ref": "#/$defs/Wide"}});
    let schema = json!({
        "type": "object",
        "properties": {"wide": {"$ref": "#/$defs/Wide"}},
        "$defs": {"Wide": {"anyOf": vec![list; 2000]}},
    });
    assert!(stubs("wide", schema).len() < 100_000);
}

#[test]
fn an_open_schema_takes_more_arguments() {
    for (more, is_open) in [
        (json!(true), true),
        (json!({"type": "string"}), true),
        (json!(false), false),
    ] {
        let text = stubs(
            "open",
            json!({"type": "object", "additionalProperties": more}),
        );
        assert_eq!(text.contains("async def open(**kwargs: Any)"), is_open);
    }
}
