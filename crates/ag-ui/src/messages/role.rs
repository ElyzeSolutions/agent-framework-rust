//! The names of the authors in both worlds.

use agent_framework_core::types::Role;
use serde_json::Value;

/// The role of a message of the client: `user`, `assistant`, `system`, `tool` or `reasoning`.
///
/// `developer` becomes `system`. A role that nobody knows becomes `user`: it gets no more trust than a person has.
#[must_use]
pub fn protocol_role(role: Option<&Value>) -> &'static str {
    let role = role.and_then(Value::as_str).unwrap_or("user");
    match role.to_lowercase().as_str() {
        "assistant" => "assistant",
        "system" | "developer" => "system",
        "tool" => "tool",
        "reasoning" => "reasoning",
        _ => "user",
    }
}

/// The role of the framework for a role of [`protocol_role`].
pub(super) fn framework_role(role: &str) -> Role {
    match role {
        "assistant" => Role::ASSISTANT,
        "system" => Role::SYSTEM,
        _ => Role::USER,
    }
}

/// The role of the protocol for a message of the framework.
pub(super) fn role_of(role: &Role) -> &'static str {
    match role.as_str() {
        "assistant" => "assistant",
        "system" => "system",
        _ => "user",
    }
}
