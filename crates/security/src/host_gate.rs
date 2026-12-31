//! Looks at what no middleware is around: the calls that the caller runs, and the answers of other gates.

use agent_framework_core::types::Content;
use agent_framework_core::{GateAnswer, ToolCall, ToolError, ToolGate};

use crate::facts::end_of;
use crate::{LabelTracker, PolicyEnforcer};

/// Nobody knows whether the call is allowed.
const UNREADABLE: &str =
    "Error: The security state of this call cannot be read. The tool did not run.";

/// The model must not read an answer without a label.
const NO_LABEL: &str = "Error: The answer to this call has no security label, so it is not shown.";

/// Asks the policy about each call for the caller, and gives the answer of another gate the label that a result of the tool has. A call
/// that the loop runs has the tracker and the policy as its middleware.
pub(crate) struct HostGate {
    tracker: LabelTracker,
    policy: Option<PolicyEnforcer>,
}

impl HostGate {
    pub(crate) const fn new(tracker: LabelTracker, policy: Option<PolicyEnforcer>) -> Self {
        Self { tracker, policy }
    }

    fn look(&self, call: &ToolCall) -> GateAnswer {
        let Some(policy) = self.policy.as_ref().filter(|_| call.is_for_host()) else {
            return GateAnswer::Pass;
        };
        match self.ask(policy, call) {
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
    fn ask(&self, policy: &PolicyEnforcer, call: &ToolCall) -> Result<Option<Content>, ToolError> {
        let mut call = copy(call);
        self.tracker.prepare(&mut call).map_err(end_of)?;
        if policy.check(&mut call)? {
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

    fn see_answer(&self, call: &ToolCall, contents: &mut Vec<Content>) {
        let given = std::mem::take(contents);
        *contents = self
            .tracker
            .label_answer(&mut copy(call), given)
            .unwrap_or_else(|_| {
                tracing::error!(
                    "The answer of a gate got no security label. The model does not get it."
                );
                vec![Content::text(NO_LABEL)]
            });
    }
}
