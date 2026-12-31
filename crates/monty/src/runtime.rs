//! The border to the interpreter.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_tools::sandbox::HostFailure;
use serde_json::Value;

use super::output::Output;
use super::{FileMount, MontyError, ResourceLimits};

/// Runs programs in the interpreter Monty.
///
/// The interpreter must be in a process of its own, and each program needs a new one: nothing of a program is left for the next one. A
/// runtime that cannot start is [`MontyError::Unavailable`]. It must never run the code in another way.
pub trait MontyRuntime: Send + Sync {
    /// Starts a program and runs it to its first question.
    fn start(&self, program: Program) -> BoxFuture<'_, Result<Started, MontyError>>;
}

/// A program that runs, and its first question.
pub type Started = (Box<dyn MontySession>, Step);

/// One program that runs. A drop must end it at once, also in the middle of a step.
pub trait MontySession: Send {
    /// Answers the last question and runs the program to the next one.
    fn resume(&mut self, answer: Answer) -> BoxFuture<'_, Result<Step, MontyError>>;
}

/// What to run.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Program {
    /// The name in the errors.
    pub script_name: &'static str,
    /// The code.
    pub code: String,
    /// The functions that the code can call, as Python declarations. With them, the interpreter checks the types before the code runs.
    pub type_stubs: Option<String>,
    /// The limits. The interpreter must keep all of them.
    pub limits: ResourceLimits,
    /// The only files that the code can reach.
    pub mounts: Arc<[FileMount]>,
    /// Where the printed text goes, while the program runs.
    pub output: Output,
}

/// Where a program is now.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Step {
    /// The code calls a function that it did not define itself.
    Call {
        /// The number of the call.
        id: u32,
        /// The name of the function.
        name: String,
        /// The arguments without a name.
        args: Vec<Value>,
        /// The arguments with a name.
        kwargs: JsonMap,
    },
    /// The code asks the system for something, for example for a file.
    System {
        /// The name of the function.
        name: String,
    },
    /// The code uses a name that nobody defined.
    Name(String),
    /// The code waits for calls that got the answer [`Answer::Later`].
    Wait(Vec<u32>),
    /// The code is done. This is the value of its last line.
    Done(Value),
}

/// The answer to a step.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Answer {
    /// The result comes later. For [`Step::Call`].
    Later,
    /// The question was wrong: the code gets an exception. For [`Step::Call`] and [`Step::System`].
    Raise(HostFailure),
    /// The interpreter answers it itself, from the mounts. For [`Step::System`].
    FromMounts,
    /// The results of all calls that the code waits for. For [`Step::Wait`].
    Results(Vec<(u32, CallAnswer)>),
}

/// The result of a call, or an exception.
pub type CallAnswer = Result<Value, HostFailure>;
