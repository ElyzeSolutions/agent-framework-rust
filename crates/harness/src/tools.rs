//! Tools that work on the state of a provider.

use agent_framework_core::{IntoToolOutput, Tool};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// A tool that runs `run` with a copy of `state`.
pub(crate) fn tool<S, A, F, B>(
    state: &S,
    name: impl Into<String>,
    description: impl Into<String>,
    schema: Value,
    run: F,
) -> Tool
where
    S: Clone + Send + Sync + 'static,
    A: DeserializeOwned + Send + 'static,
    F: Fn(S, A) -> B + Send + Sync + 'static,
    B: Future<Output: IntoToolOutput> + Send + 'static,
{
    let state = state.clone();
    Tool::with_schema(name, description, schema, move |arguments: A, _| {
        run(state.clone(), arguments)
    })
}

/// The schema of an object.
pub(crate) fn object(properties: &Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required})
}

/// The schema of a list.
pub(crate) fn list_of(items: &Value) -> Value {
    json!({"type": "array", "items": items})
}

/// The same with a hint for the model.
pub(crate) fn list_with_hint(items: &Value, description: &str) -> Value {
    json!({"type": "array", "items": items, "description": description})
}

/// The schema of a value with a hint for the model.
pub(crate) fn hint(kind: &str, description: &str) -> Value {
    json!({"type": kind, "description": description})
}

/// The same for a value that can be null.
pub(crate) fn hint_or_null(kind: &str, description: &str) -> Value {
    json!({"type": [kind, "null"], "description": description})
}

/// The input of a tool without arguments.
#[derive(serde::Deserialize)]
pub(crate) struct NoInput {}
