//! `ChatCompletion/ChatRoleTests.cs`

use agent_framework_types::Role;
use serde_json::json;

use crate::support::is_saved;

#[test]
fn singletons_use_known_values() {
    for (role, name) in [
        (Role::SYSTEM, "system"),
        (Role::USER, "user"),
        (Role::ASSISTANT, "assistant"),
        (Role::TOOL, "tool"),
    ] {
        assert_eq!(role.as_str(), name);
        is_saved(&role, &json!(name));
    }
}
