//! A message between two executors.

use agent_framework_core::telemetry::TraceContext;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::{DataType, DataValue};

/// Whether a message is normal or carries an answer from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MessageKind {
    /// A message of an executor, or the input of the run.
    #[default]
    Standard,
    /// The answer to a request to the outside.
    Response,
}

/// A message that waits for its round.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WorkflowMessage {
    /// The content.
    pub data: DataValue,
    /// The executor that sent it.
    pub source_id: String,
    /// The only executor that gets it. Without one, each edge of the source gets it.
    #[serde(default)]
    pub target_id: Option<String>,
    /// Normal, or an answer.
    #[serde(default, rename = "type")]
    pub kind: MessageKind,
    /// The request that this message answers.
    #[serde(default, rename = "original_request_info_event")]
    pub request: Option<RequestInfo>,
    /// The spans that sent it, so the spans of its way can point to them. A list of a fan-in has one for each of its messages. They
    /// are also in a checkpoint. Empty when nobody keeps the spans.
    #[serde(
        default,
        deserialize_with = "read_trace_contexts",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub trace_contexts: Vec<TraceContext>,
}

/// Telemetry never stops a workflow, so anything else than a list of trace contexts counts as none.
fn read_trace_contexts<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<TraceContext>, D::Error> {
    let value = Value::deserialize(from)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

impl WorkflowMessage {
    /// A normal message.
    #[must_use]
    pub fn new(data: DataValue, source_id: impl Into<String>) -> Self {
        Self {
            data,
            source_id: source_id.into(),
            target_id: None,
            kind: MessageKind::Standard,
            request: None,
            trace_contexts: Vec::new(),
        }
    }

    /// Sends the message to one executor only.
    #[must_use]
    pub fn to(mut self, target_id: impl Into<String>) -> Self {
        self.target_id = Some(target_id.into());
        self
    }

    /// The answer to a request. It goes back to the executor that asked.
    #[must_use]
    pub fn answer(request: RequestInfo, data: DataValue) -> Self {
        Self {
            data,
            source_id: internal_source(&request.source_executor_id),
            target_id: Some(request.source_executor_id.clone()),
            kind: MessageKind::Response,
            request: Some(request),
            trace_contexts: Vec::new(),
        }
    }
}

/// The source of a message that comes from outside of the graph.
#[must_use]
pub fn internal_source(executor_id: &str) -> String {
    format!("internal:{executor_id}")
}

/// A question of an executor to the outside, for example to a person.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "request_info")]
#[non_exhaustive]
pub struct RequestInfo {
    /// The id for the answer.
    pub request_id: String,
    /// The executor that asks and gets the answer.
    pub source_executor_id: String,
    /// The question.
    pub data: DataValue,
    /// The type of the answer.
    pub response_type: DataType,
}

impl RequestInfo {
    /// A question of this executor.
    #[must_use]
    pub fn new(
        request_id: impl Into<String>,
        source_executor_id: impl Into<String>,
        data: DataValue,
        response_type: DataType,
    ) -> Self {
        Self {
            request_id: request_id.into(),
            source_executor_id: source_executor_id.into(),
            data,
            response_type,
        }
    }
}
