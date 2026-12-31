//! `test_tools.py`: tools.

mod arguments;
mod context;
mod declare;
mod describe;
mod fixed_values;
mod limits;
mod lists;
mod raw_results;
mod result_parsers;
mod saved;
mod schema_order;
mod telemetry;
mod threads;

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{Tool, ToolContext, ToolError};
use serde_json::Value;

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Numbers {
    x: i64,
    y: i64,
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct Nothing {}

fn map(value: Value) -> JsonMap {
    let Value::Object(map) = value else {
        panic!("not an object: {value}")
    };
    map
}

/// Calls the tool as a program does, and joins the texts of the result.
async fn call(tool: &Tool, arguments: Value) -> Result<String, ToolError> {
    let contents = tool.invoke(map(arguments), ToolContext::default()).await?;
    Ok(contents.iter().filter_map(Content::as_text).collect())
}

/// The whole text of an error about arguments.
async fn argument_error(tool: &Tool, arguments: Value) -> String {
    match call(tool, arguments).await {
        Err(ToolError::InvalidArguments(error)) => error.detail,
        other => panic!("the arguments were accepted: {other:?}"),
    }
}

/// The schema without `title`. A title has no meaning for a model, and Python and Rust choose other ones.
fn schema(tool: &Tool) -> Value {
    fn clean(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.retain(|key, value| key != "title" || !value.is_string());
                fields.values_mut().for_each(clean);
            }
            Value::Array(items) => items.iter_mut().for_each(clean),
            _ => {}
        }
    }
    let mut schema = tool.spec().parameters.as_ref().clone();
    clean(&mut schema);
    schema
}
