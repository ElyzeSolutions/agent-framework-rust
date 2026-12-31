//! Agents as nodes of a workflow.
//!
//! - `executor`: makes an executor out of an agent.
//! - `messages`: what goes in and what comes out.
//! - `memory`: what the executor keeps between its runs and in a checkpoint.
//! - `requests`: the questions of an agent to the outside, and their answers.
//! - `turn`: one run of the agent. `operations` knows the parts of its stream.
//! - `values`: values of the program for the agents of a run.

mod executor;
mod memory;
mod messages;
mod operations;
mod requests;
mod turn;
mod values;

pub use executor::AgentExecutor;
pub(crate) use executor::executor_id;
pub use messages::{AgentExecutorRequest, AgentExecutorResponse};
pub(crate) use values::RUN_VALUES;
pub use values::RunValues;
