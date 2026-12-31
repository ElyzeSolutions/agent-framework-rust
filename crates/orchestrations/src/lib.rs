//! Teams of agents, as ready workflows.
//!
//! - [`SequentialBuilder`]: the agents work one after the other on the same conversation.
//! - [`ConcurrentBuilder`]: the agents work at the same time, and an aggregator joins their answers.
//! - [`GroupChatBuilder`]: the agents talk with each other, and an orchestrator says who speaks next.
//! - [`HandoffBuilder`]: an agent answers the person, or gives the conversation to another agent.
//! - [`MagenticBuilder`]: a manager makes a plan, gives instructions to the agents, and looks at the progress.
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
mod conversation;
mod fences;
mod group_chat;
mod handoff;
mod input;
mod leader;
mod magentic;
mod participant;
mod sequential;
mod settings;
mod team;

pub use approval::{AgentApproval, AgentRequestInfoResponse, request_info_executor};
pub use concurrent::ConcurrentBuilder;
pub use conversation::clean_conversation;
pub use fences::fence_bodies;
pub use group_chat::{
    AgentManager, AgentOrchestrationOutput, GroupChatBuilder, GroupChatDecision, GroupChatManager,
    GroupChatState, RoundRobinManager,
};
pub use handoff::{
    AutonomousMode, HANDOFF_INSTRUCTIONS, HANDOFF_SENT, HandoffAgentUserRequest, HandoffBuilder,
    HandoffSentEvent, SharedToolCalls, handoff_tool_name,
};
pub use magentic::{
    MAGENTIC_MANAGER_NAME, MAGENTIC_ORCHESTRATOR_EVENT, MagenticBuilder, MagenticContext,
    MagenticManager, MagenticOrchestratorEvent, MagenticPlanReviewRequest,
    MagenticPlanReviewResponse, MagenticProgressLedger, MagenticProgressLedgerItem,
    MagenticPrompts, MagenticResetSignal, MagenticTaskLedger, StandardMagenticManager,
};
pub use participant::{Participant, ParticipantName};
pub use sequential::SequentialBuilder;
pub use team::{
    GROUP_CHAT_EVENT, GroupChatEvent, GroupChatParticipantMessage, GroupChatRequestMessage,
    GroupChatResponseMessage, TeamMember,
};

use agent_framework_core::types::{Error, ErrorKind};

/// A mistake in the settings of a builder.
fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
