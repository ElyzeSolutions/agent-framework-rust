//! Changes of the state.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

/// The state with these changes. A field of `update` replaces the whole old field.
#[must_use]
pub fn merge_state(current: &JsonMap, update: &JsonMap) -> JsonMap {
    let mut state = current.clone();
    state.extend(update.clone());
    state
}

/// The value for the state in the arguments of a tool: one argument, or with `*` all of them.
#[must_use]
pub fn state_of_arguments(arguments: &JsonMap, name: &str) -> Option<Value> {
    if arguments.is_empty() {
        None
    } else if name == "*" {
        Some(arguments.clone().into())
    } else {
        arguments.get(name).cloned()
    }
}
