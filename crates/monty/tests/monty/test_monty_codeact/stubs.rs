//! The declarations for the check of the types. In Python they come from the function, here from the schema.

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use agent_framework_monty::parts::type_stubs;
use serde_json::{Value, json};

#[expect(clippy::needless_pass_by_value, reason = "the calls are shorter")]
fn stub(name: &str, properties: Value, required: Value) -> Tool {
    let schema = json!({"type": "object", "properties": properties, "required": required});
    Tool::with_schema(name, "", schema, |_: JsonMap, _| async { "" })
}

#[test]
fn test_generate_type_stubs_emits_dsl_and_tool_signatures() {
    let properties = json!({"x": {"type": "integer"}, "y": {"type": "string", "default": "z"}});
    let stubs = type_stubs(&[stub("custom", properties, json!(["x"]))]);
    assert!(stubs.contains("async def call_tool(name: str, **kwargs: Any) -> Any:"));
    // A tool of Rust does not say what it gives back.
    assert!(stubs.contains("async def custom(*, x: int, y: str = ...) -> Any:"));
    assert!(!stubs.contains("when_any"));
}

#[test]
fn test_generate_type_stubs_declares_every_parameter_keyword_only() {
    let text = json!({"anyOf": [{"type": "string"}, {"type": "null"}], "default": null});
    let limit = json!({"type": "integer", "default": 1000});
    let stubs = type_stubs(&[
        stub(
            "two",
            json!({"limit": limit, "tenant_id": text.clone()}),
            json!([]),
        ),
        stub("one", json!({"tenant_id": text}), json!([])),
        stub("no_parameters", json!({}), json!([])),
    ]);
    let two = "async def two(*, limit: int = ..., tenant_id: str | None = ...) -> Any:";
    assert!(stubs.contains(two));
    assert!(stubs.contains("async def one(*, tenant_id: str | None = ...) -> Any:"));
    assert!(stubs.contains("async def no_parameters() -> Any:"));
}

#[test]
fn test_generate_type_stubs_omits_parameters_guest_code_cannot_supply() {
    // The context of a tool is no part of its schema.
    let schema = json!({
        "type": "object",
        "properties": {"query": {"type": "string"}},
        "required": ["query"],
    });
    let tool = Tool::with_context("with_context", "", schema_run);
    let same = Tool::with_schema("plain", "", schema, |_: JsonMap, _| async { "" });
    let stubs = type_stubs(&[tool, same]);
    assert!(stubs.contains("async def with_context(*, query: str) -> Any:"));
    assert!(stubs.contains("async def plain(*, query: str) -> Any:"));
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Query {
    query: String,
}

async fn schema_run(query: Query, context: agent_framework_core::ToolContext) -> String {
    query.query + &context.id
}

#[test]
fn test_generate_type_stubs_preserves_none_and_optional() {
    let stubs = type_stubs(&[
        stub("plain", json!({"x": {"type": "integer"}}), json!(["x"])),
        stub(
            "optional_param",
            json!({"x": {"type": ["integer", "null"]}}),
            json!([]),
        ),
        stub(
            "union_param",
            json!({"x": {"anyOf": [{"type": "integer"}, {"type": "string"}, {"type": "null"}]}}),
            json!(["x"]),
        ),
    ]);
    assert!(stubs.contains("async def plain(*, x: int) -> Any:"));
    assert!(stubs.contains("async def optional_param(*, x: int | None = ...) -> Any:"));
    assert!(stubs.contains("async def union_param(*, x: int | str | None) -> Any:"));
}

#[test]
fn test_generate_type_stubs_skips_non_identifier_tool_names() {
    let make = |name: &str| stub(name, json!({"x": {"type": "integer"}}), json!(["x"]));
    let stubs = type_stubs(&[
        make("weird-name"),
        make("broken\n    pass\nasync def injected"),
        make("async"),
        make("normal"),
    ]);
    assert!(stubs.contains("async def normal(*, x: int) -> Any:"));
    for part in ["weird-name", "injected", "async def async("] {
        assert!(!stubs.contains(part));
    }
}
