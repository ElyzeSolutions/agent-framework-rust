mod approval;
mod fields;
mod results;

use agent_framework_core::types::Error;
use agent_framework_declarative::{McpToolHandler, WorkflowFactory};
use serde_json::{Value, json};

use crate::support::flow::{Flow, Ran};

const URL: &str = "https://mcp.example/api";

fn factory(handler: impl McpToolHandler + 'static) -> WorkflowFactory {
    WorkflowFactory::new().mcp_tool_handler(handler)
}

/// A definition with one call and these fields. A field that is `null` is not there.
fn definition(fields: Value) -> Value {
    let mut action = json!({
        "kind": "InvokeMcpTool",
        "id": "mcp_action",
        "serverUrl": URL,
        "toolName": "search",
    });
    let Value::Object(fields) = fields else {
        panic!("the fields must be an object")
    };
    action.as_object_mut().unwrap().extend(fields);
    json!({"name": "mcp_test", "actions": [action]})
}

fn flow(handler: impl McpToolHandler + 'static, fields: Value) -> Flow {
    Flow::with(factory(handler), definition(fields))
}

async fn run(handler: impl McpToolHandler + 'static, fields: Value) -> Ran {
    flow(handler, fields).run(json!({})).await
}

async fn fails(handler: impl McpToolHandler + 'static, fields: Value) -> Error {
    let ran = flow(handler, fields).try_run(json!({})).await;
    ran.err().expect("the call must fail")
}
