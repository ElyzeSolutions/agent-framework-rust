//! Workflows as normal async functions.
//!
//! A [`FunctionWorkflow`] is one function. Each part with an effect is a [`Step`]. The result of a step is kept, so the function can
//! start again from its beginning after a question or a crash, and no finished step runs twice.

mod begin;
mod context;
mod drive;
mod key;
mod output;
mod place;
mod step;
mod workflow;

pub use context::RunContext;
pub use output::FunctionOutput;
pub use step::Step;
pub use workflow::{FunctionWorkflow, FunctionWorkflowBuilder};
