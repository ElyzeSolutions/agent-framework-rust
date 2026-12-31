//! Values of the program for a tool.

use agent_framework_core::types::Content;
use agent_framework_core::{Tool, ToolContext, Values};
use serde_json::{Value, json};

use super::{map, schema};

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct ToolInput {
    x: i64,
}

fn one_number() -> Value {
    json!({"properties": {"x": {"type": "integer"}}, "required": ["x"], "type": "object"})
}

async fn run(input: ToolInput, context: ToolContext) -> String {
    let user = context.values.json("user_id").and_then(Value::as_str);
    format!("x={}, user={}", input.x, user.unwrap_or("unknown"))
}

async fn call(tool: &Tool, arguments: Value, user: &str) -> String {
    let context = ToolContext {
        values: Values::new().with_json("user_id", user),
        ..ToolContext::default()
    };
    let contents = tool.invoke(map(arguments), context).await.unwrap();
    contents.iter().filter_map(Content::as_text).collect()
}

#[tokio::test]
async fn test_ai_function_with_explicit_invocation_context() {
    let tool = Tool::with_context("tool_with_context", "A tool that accepts context.", run);
    assert_eq!(schema(&tool), one_number());
    let text = call(&tool, json!({"x": 7}), "ctx-user").await;
    assert_eq!(text, "x=7, user=ctx-user");
}

#[tokio::test]
async fn test_ai_function_with_explicit_schema_and_typed_ctx() {
    let tool = Tool::with_schema("tool_with_schema", "", one_number(), run);
    assert_eq!(schema(&tool), one_number());
    let text = call(&tool, json!({"x": 11}), "typed-schema-user").await;
    assert_eq!(text, "x=11, user=typed-schema-user");
}
