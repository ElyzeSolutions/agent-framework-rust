//! A tool for tests that never call it.

use agent_framework_core::Tool;
use serde_json::{Value, json};

/// A tool without arguments.
pub fn tool(name: &str, description: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema(name, description, schema, async |_: Value, _| "ok")
}
