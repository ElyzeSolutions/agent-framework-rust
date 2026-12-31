//! `Harness/ToolApproval/ToolApprovalAgentTests.cs`.
//!
//! .NET puts a mock in the place of the agent, which makes the requests. Here a real agent makes them from the calls of a fake model, so
//! the tests also show which tool runs.

mod always;
mod double_ids;
mod queue;
mod rules;
mod usage;

use agent_framework_core::types::Content;
use agent_framework_core::{Session, Tool};
use agent_framework_harness::ToolApproval;
use agent_framework_harness::approval::{ToolApprovalRule, always_approve_tool};

use crate::talk::{Talk, approvals, empty_call, guarded};

/// A conversation with one tool, `read`, which a person must approve.
fn read_file() -> (Talk, Tool) {
    let tool = guarded("read", "text");
    (Talk::new(tool.clone(), ToolApproval::new()), tool)
}

/// The model wants to call `read`. This is the request.
async fn asks(talk: &Talk, call_id: &str) -> Content {
    talk.calls([empty_call(call_id, "read")]);
    approvals(&talk.run("read it").await).remove(0)
}

fn rules(session: &Session) -> Vec<ToolApprovalRule> {
    ToolApproval::new().rules(session).unwrap()
}

/// "Always" for this request.
fn always(request: &Content) -> Content {
    always_approve_tool(request, Some("User said always")).unwrap()
}
