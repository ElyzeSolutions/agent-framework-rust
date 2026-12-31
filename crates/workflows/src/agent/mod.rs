//! Agents as nodes of a workflow.
//!
//! - `executor`: makes an executor out of an agent.
//! - `host`: the agent inside, for an executor with rules of its own.
//! - `messages`: what goes in and what comes out.
//! - `memory`: what the executor keeps between its runs and in a checkpoint.
//! - `requests`: the questions of an agent to the outside, and their answers.
//! - `turn`: one run of the agent. `operations` knows the parts of its stream.
//! - `values`: values of the program for the agents of a run.

mod executor;
mod host;
mod memory;
mod messages;
mod operations;
mod requests;
mod turn;
mod values;

pub use executor::{AgentContext, AgentExecutor};
pub use host::AgentHost;
pub use messages::{AgentExecutorRequest, AgentExecutorResponse};
pub(crate) use values::RUN_VALUES;
pub use values::RunValues;
