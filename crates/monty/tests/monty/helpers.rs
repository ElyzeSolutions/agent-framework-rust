//! Small tools, and what a provider adds to a run.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ContextProvider as _, Json, Tool, Turn};
use agent_framework_monty::MontyCodeActProvider;
use serde_json::json;

/// What a provider adds to a run.
pub async fn turn_of(provider: &MontyCodeActProvider) -> Turn {
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    turn
}

/// A tool with two whole numbers.
pub fn numbers(name: &str, text: &str, describe: [&str; 2], run: fn(i64, i64) -> i64) -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "a": {"type": "integer", "description": describe[0]},
            "b": {"type": "integer", "description": describe[1]},
        },
        "required": ["a", "b"],
    });
    Tool::with_schema(name, text, schema, move |values: JsonMap, _| {
        let number = |name: &str| values[name].as_i64().unwrap();
        std::future::ready(Json(run(number("a"), number("b"))))
    })
}

pub fn add_tool() -> Tool {
    let texts = ["First addend", "Second addend"];
    numbers("add_tool", "Add two integers.", texts, |a, b| a + b)
}

pub fn mul_tool() -> Tool {
    let texts = ["First factor", "Second factor"];
    numbers("mul_tool", "Multiply two integers.", texts, |a, b| a * b)
}
