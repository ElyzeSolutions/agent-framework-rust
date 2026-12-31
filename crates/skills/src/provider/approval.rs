//! Rules that approve skill tools without a person.

use agent_framework_core::types::FunctionCall;

use super::{LOAD_SKILL, READ_SKILL_RESOURCE, RUN_SKILL_SCRIPT};

/// Approves the two tools that only read: `load_skill` and `read_skill_resource`.
///
/// The rule looks at the name only. So a program must not add a tool of its own with one of these names. A call that a server runs is
/// never approved, whatever its name is.
#[must_use]
pub fn approve_reading_skills(call: &FunctionCall) -> bool {
    is_local(call) && [LOAD_SKILL, READ_SKILL_RESOURCE].contains(&call.name.as_str())
}

/// Approves all three skill tools, also the one that runs scripts. See [`approve_reading_skills`] for its limits.
#[must_use]
pub fn approve_all_skill_tools(call: &FunctionCall) -> bool {
    approve_reading_skills(call) || (is_local(call) && call.name == RUN_SKILL_SCRIPT)
}

fn is_local(call: &FunctionCall) -> bool {
    !call.hosted && call.server_name.is_none()
}
