//! Approvals of a run: what waits in the session, standing approvals, and approvals without a person.

mod batches;
mod queue;
mod resuming;
mod rules;
mod single_steps;
mod stateless;
mod structured;
mod together_with_host;

use agent_framework_harness::ToolApproval;
use agent_framework_harness::approval::ToolApprovalRule;

#[test]
fn test_tool_approval_rule_preserves_tool_name_whitespace() {
    let rule = ToolApprovalRule::new("run_shell ").unwrap();
    assert_eq!(rule.tool_name(), "run_shell ");
    let saved = serde_json::to_value(&rule).unwrap();
    let restored: ToolApprovalRule = serde_json::from_value(saved).unwrap();
    assert_eq!(restored.tool_name(), "run_shell ");
}

/// Approves this tool without a person.
fn allows(name: &'static str) -> ToolApproval {
    ToolApproval::new().approve_if(move |call| call.name == name)
}
