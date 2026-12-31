//! What the screen asks for.

use agent_framework_core::types::JsonMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::resume_form::{read_answer_list, read_questions};
use super::{Interrupt, ResumeEntry};

/// The body of a request. Only `messages` is needed.
///
/// All of it comes from a stranger. Who the person is and which state is trusted never stand here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunInput {
    /// The conversation. The messages stay as they came.
    pub messages: Vec<JsonMap>,
    /// An id for the run.
    #[serde(default, alias = "runId", skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    /// The id of the conversation.
    #[serde(default, alias = "threadId", skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// The state that the agent and the screen share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<JsonMap>,
    /// Tools that the client runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<JsonMap>>,
    /// Facts for the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Vec<JsonMap>>,
    /// More values for the agent.
    #[serde(
        default,
        alias = "forwardedProps",
        skip_serializing_if = "Option::is_none"
    )]
    pub forwarded_props: Option<JsonMap>,
    /// The run that started this one.
    #[serde(
        default,
        alias = "parentRunId",
        skip_serializing_if = "Option::is_none"
    )]
    pub parent_run_id: Option<String>,
    /// The questions that the client knows.
    #[serde(
        default,
        alias = "availableInterrupts",
        deserialize_with = "read_questions",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<Vec<Interrupt>>")]
    pub available_interrupts: Option<Vec<Interrupt>>,
    /// The answers to the questions of the last run.
    #[serde(
        default,
        deserialize_with = "read_answer_list",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Option<Vec<ResumeEntry>>")]
    pub resume: Option<Vec<ResumeEntry>>,
}
