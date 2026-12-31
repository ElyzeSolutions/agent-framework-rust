//! A pause of a run, and the answer of the person.

use agent_framework_core::types::JsonMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A question that a run waits for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Interrupt {
    /// The id that the answer must name.
    pub id: String,
    /// Why the run waits, for example `tool_call` or `input_required`.
    pub reason: String,
    /// A text for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The call that waits.
    #[serde(
        default,
        alias = "tool_call_id",
        skip_serializing_if = "Option::is_none"
    )]
    pub tool_call_id: Option<String>,
    /// The JSON schema of the answer.
    #[serde(
        default,
        alias = "response_schema",
        skip_serializing_if = "Option::is_none"
    )]
    pub response_schema: Option<JsonMap>,
    /// When the question ends, as a date of ISO 8601.
    #[serde(default, alias = "expires_at", skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// More about the question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<JsonMap>,
    /// Fields that this version does not know.
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: JsonMap,
}

/// The answer to one [`Interrupt`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ResumeEntry {
    /// The id of the question.
    #[serde(alias = "interrupt_id")]
    pub interrupt_id: String,
    /// Did the person answer?
    #[serde(default)]
    pub status: ResumeStatus,
    /// What the person said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    /// More about the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<JsonMap>,
}

impl ResumeEntry {
    /// The answer to the question with this id.
    #[must_use]
    pub fn new(
        interrupt_id: impl Into<String>,
        status: ResumeStatus,
        payload: Option<Value>,
    ) -> Self {
        Self {
            interrupt_id: interrupt_id.into(),
            status,
            payload,
            metadata: None,
        }
    }
}

/// What a person did with a question.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ResumeStatus {
    /// There is an answer.
    #[default]
    Resolved,
    /// The person closed the question without an answer.
    Cancelled,
}
