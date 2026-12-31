//! A look at a call before anybody is asked about it.

use agent_framework_types::Content;

use super::ToolCall;

/// What a [`ToolGate`] says about a call. No answer approves a call: a tool that needs a person still needs one.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum GateAnswer {
    /// The gate has nothing against the call. It goes its normal way.
    Pass,
    /// The call does not run, and nobody is asked. The model reads this text as its result.
    Refuse(String),
    /// The call does not run, and nobody is asked. These parts are its result.
    Answer(Vec<Content>),
    /// The same, and the run ends after the other calls of this answer.
    End(Vec<Content>),
    /// A person must decide first, also when the tool does not ask for it. This is the question, as an approval request. Its id and its
    /// properties count. The call in it is always the one of the model.
    Ask(Box<Content>),
}

/// Looks at each new call of the model, before a person is asked, before the host gets it and before it runs.
///
/// Tool middleware comes later: only around a tool that runs, so after the approval. A gate is the place for a rule that needs no
/// person, for example that a tool is of no use in this state of the run.
///
/// It must answer at once, because the run waits for it. Prepare slow facts before, for example in chat middleware. A call that a gate
/// let pass and that a person approved later does not come here again. Only a call for the caller has a second look, because no
/// middleware is around it: see [`check_released`](Self::check_released).
///
/// ```
/// use agent_framework_core::{GateAnswer, ToolCall, ToolGate};
///
/// struct ClosedOnSunday;
///
/// impl ToolGate for ClosedOnSunday {
///     fn check(&self, call: &ToolCall) -> GateAnswer {
///         if call.arguments.get("day").is_some_and(|day| day == "Sunday") {
///             return GateAnswer::Refuse("The office is closed on Sunday.".to_owned());
///         }
///         GateAnswer::Pass
///     }
/// }
/// ```
pub trait ToolGate: Send + Sync {
    /// Looks at one call. Its arguments are checked already when they fit the tool. Else they are the ones of the model.
    fn check(&self, call: &ToolCall) -> GateAnswer;

    /// Looks at a call for the caller that waited, directly before the caller gets it: a person approved it, or it had to wait for other
    /// calls. [`ToolCall::request_id`] names the question that the person answered.
    fn check_released(&self, call: &ToolCall) -> GateAnswer {
        let _ = call;
        GateAnswer::Pass
    }

    /// Another gate answered the call. This one can change the parts of the result, for example to give them a label.
    fn see_answer(&self, call: &ToolCall, contents: &mut Vec<Content>) {
        let _ = (call, contents);
    }
}
