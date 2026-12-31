//! Tools for the actions of a workflow.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Tool, ToolError};
use serde_json::{Value, json};

/// A tool that takes each argument and gives a value.
pub fn gives_value(name: &str, run: impl Fn(&JsonMap) -> Value + Send + Sync + 'static) -> Tool {
    let run = move |arguments: JsonMap, _| {
        let value = run(&arguments);
        async move { Ok::<_, ToolError>(value) }
    };
    Tool::with_schema(name, "", json!({"type": "object"}), run)
}

/// A tool that remembers its arguments and gives them back.
pub fn echo(name: &str) -> (Tool, Arc<Mutex<Vec<Value>>>) {
    let calls = Arc::<Mutex<Vec<Value>>>::default();
    let seen = Arc::clone(&calls);
    let tool = gives_value(name, move |arguments| {
        let arguments = Value::from(arguments.clone());
        seen.lock().unwrap().push(arguments.clone());
        arguments
    });
    (tool, calls)
}
