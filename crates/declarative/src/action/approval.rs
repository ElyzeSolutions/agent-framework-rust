//! The answer of a person who decides whether a tool can run.

use agent_framework_core::types::{Message, Result};
use agent_framework_workflows::{DataType, WorkflowData};
use serde::{Deserialize, Serialize};

use crate::message;
use crate::value::{Record, Value};

/// The decision about one call of a tool. Only `true` runs it: a text or a number is no decision, and the run refuses it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ToolApprovalResponse {
    /// True runs the tool.
    pub approved: bool,
    /// Why, in the words of the person.
    #[serde(default)]
    pub reason: Option<String>,
}

impl ToolApprovalResponse {
    /// The tool can run.
    #[must_use]
    pub fn approve() -> Self {
        Self {
            approved: true,
            reason: None,
        }
    }

    /// The tool must not run.
    #[must_use]
    pub fn reject() -> Self {
        Self {
            approved: false,
            reason: None,
        }
    }

    /// Adds the reason.
    #[must_use]
    pub fn because(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// The value in place of a result.
    pub(super) fn as_result(&self) -> Value {
        Record::new()
            .with("approved", false)
            .with("rejected", true)
            .with(
                "reason",
                self.reason.clone().map_or(Value::Blank, Value::from),
            )
            .into()
    }

    /// The messages in place of a result.
    pub(super) fn as_messages(&self, function: &str) -> Result<Value> {
        let reason = self.reason.as_deref().filter(|reason| !reason.is_empty());
        let reason = reason.unwrap_or("No reason provided");
        let text = format!("Function '{function}' was rejected: {reason}");
        Ok(Value::Table(vec![message::to_value(&Message::assistant(
            text,
        ))?]))
    }
}

impl WorkflowData for ToolApprovalResponse {
    fn data_type() -> DataType {
        DataType::named("tool_approval_response")
    }
}
