//! Looks at the calls that the caller runs. No middleware is around them, so the policy has to look before the caller gets them.

use agent_framework_core::types::Content;
use agent_framework_core::{GateAnswer, ToolCall, ToolError, ToolGate};

use crate::facts::end_of;
use crate::{LabelTracker, PolicyEnforcer};

/// Nobody knows whether the call is allowed.
const UNREADABLE: &str =
    "Error: The security state of this call cannot be read. The tool did not run.";

/// Asks the policy about each call for the caller. A call that the loop runs has the tracker and the policy as its middleware.
pub(crate) struct HostGate {
    tracker: LabelTracker,
    policy: PolicyEnforcer,
}

impl HostGate {
    pub(crate) const fn new(tracker: LabelTracker, policy: PolicyEnforcer) -> Self {
        Self { tracker, policy }
    }

    fn look(&self, call: &ToolCall) -> GateAnswer {
        if !call.is_for_host() {
            return GateAnswer::Pass;
        }
        match self.ask(call) {
            Ok(None) => GateAnswer::Pass,
            Ok(Some(question)) => GateAnswer::Ask(Box::new(question)),
            Err(ToolError::EndRun(Some(contents))) => GateAnswer::End(contents),
            Err(_) => {
                tracing::error!(
                    "The policy cannot decide about a call for the caller. The run ends."
                );
                GateAnswer::End(vec![Content::text(UNREADABLE)])
            }
        }
    }

    /// The question for a person. `None`: the caller may have the call.
    fn ask(&self, call: &ToolCall) -> Result<Option<Content>, ToolError> {
        let mut call = copy(call);
        self.tracker.prepare(&mut call).map_err(end_of)?;
        if self.policy.check(&mut call)? {
            return Ok(None);
        }
        let question = call.output.into_iter().flatten().next();
        question.map(Some).ok_or(ToolError::EndRun(None))
    }
}

/// The gate only reads the call, and the tracker writes its notes into it.
fn copy(call: &ToolCall) -> ToolCall {
    let copy = ToolCall::new(
        call.tool().clone(),
        call.arguments.clone(),
        call.context.clone(),
    );
    let copy = if call.is_approved() {
        copy.approved()
    } else {
        copy
    };
    match call.request_id() {
        Some(id) => copy.answers(id),
        None => copy,
    }
}

impl ToolGate for HostGate {
    fn check(&self, call: &ToolCall) -> GateAnswer {
        self.look(call)
    }

    fn check_released(&self, call: &ToolCall) -> GateAnswer {
        self.look(call)
    }
}
