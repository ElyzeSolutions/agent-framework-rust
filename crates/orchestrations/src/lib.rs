//! Teams of agents, as ready workflows.
//!
//! - [`SequentialBuilder`]: the agents work one after the other on the same conversation.
//! - [`ConcurrentBuilder`]: the agents work at the same time, and an aggregator joins their answers.
//!
//! Each builder takes agents and own executors as [`Participant`]s and gives a normal
//! [`Workflow`](agent_framework_workflows::Workflow): it can stream, stop, save checkpoints, ask a person, and be an agent itself.
//! The events of a stream name the executor that speaks. It has the name of its agent.
//!
//! ```
//! # use std::sync::Arc;
//! # use agent_framework_core::{Agent, types::{AgentResponse, Result}};
//! # use agent_framework_orchestrations::SequentialBuilder;
//! # async fn example(writer: Arc<dyn Agent>, reviewer: Arc<dyn Agent>) -> Result<()> {
//! let workflow = SequentialBuilder::new([&writer, &reviewer]).build()?;
//! let result = workflow.run("Write a slogan for a bicycle.".to_owned()).await?;
//! for answer in result.outputs::<AgentResponse>() {
//!     println!("{}", answer.text());
//! }
//! # Ok(())
//! # }
//! ```

mod approval;
mod concurrent;
mod input;
mod participant;
mod sequential;
mod settings;

pub use approval::{AgentApproval, AgentRequestInfoResponse, request_info_executor};
pub use concurrent::ConcurrentBuilder;
pub use participant::{Participant, ParticipantName};
pub use sequential::SequentialBuilder;

use agent_framework_core::types::{Error, ErrorKind};

/// A mistake in the settings of a builder.
fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
