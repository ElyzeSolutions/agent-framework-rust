//! A question to the program whether a tool may run.

use std::collections::BTreeSet;

use agent_framework_types::{FunctionCall, JsonMap, shown_arguments};

use super::ToolSpec;

/// A question to a function of the program: may this call of a tool run?
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ApprovalQuestion {
    /// The call as a person must see it. An argument that the program sets has the text
    /// [`SET_BY_THE_PROGRAM`](agent_framework_types::SET_BY_THE_PROGRAM) in place of the value of the model, because that value does not
    /// go out.
    pub call: FunctionCall,
    /// The names of the arguments that the program sets.
    pub forced_arguments: BTreeSet<String>,
}

impl ApprovalQuestion {
    /// The question about a call of the tool with this spec.
    pub fn new(spec: &ToolSpec, call_id: impl Into<String>, arguments: JsonMap) -> Self {
        let forced_arguments = spec.forced_arguments.clone();
        let arguments = shown_arguments(arguments, &forced_arguments);
        Self {
            call: FunctionCall::new(call_id, &spec.name, arguments),
            forced_arguments,
        }
    }
}
