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
}

/// Looks at each new call of the model, before a person is asked, before the host gets it and before it runs.
///
/// Tool middleware comes later: only around a tool that runs, so after the approval. A gate is the place for a rule that needs no
/// person, for example that a tool is of no use in this state of the run.
///
/// It must answer at once, because the run waits for it. Prepare slow facts before, for example in chat middleware. A call that a gate
/// let pass and that a person approved later does not come here again.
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
}
