//! `ApprovalComputationTests.cs`

use agent_framework_core::Tool;
use agent_framework_hyperlight::{CodeActApproval, HyperlightOptions};

use crate::common::{Fake, compute, provider, said, with_tools};

fn asks(approval: CodeActApproval, tools: Vec<Tool>) -> bool {
    let sandboxes = Fake::new(|_, _| Ok(said(""))).sandboxes();
    let options = HyperlightOptions {
        approval,
        ..with_tools(tools)
    };
    provider(&sandboxes, options).tool().spec().needs_approval
}

#[test]
fn always_require_returns_true_with_no_tools() {
    assert!(asks(CodeActApproval::Always, vec![]));
}

#[test]
fn always_require_returns_true_even_without_approval_tool() {
    assert!(asks(CodeActApproval::Always, vec![compute()]));
}

#[test]
fn never_require_no_tools_returns_false() {
    assert!(!asks(CodeActApproval::default(), vec![]));
}

#[test]
fn never_require_no_approval_required_tool_returns_false() {
    assert!(!asks(CodeActApproval::default(), vec![compute()]));
}
