//! How far a tool is.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How far a tool is, while it works. The model never sees it, and no store keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ToolProgress {
    /// The framework id of the call. It is unique in the conversation.
    pub id: String,
    /// The id of the provider. It can repeat.
    pub call_id: String,
    /// What the tool says. Its form is a matter between the tool and the program.
    pub value: Value,
}

impl ToolProgress {
    /// The progress of this call.
    pub fn new(id: impl Into<String>, call_id: impl Into<String>, value: impl Into<Value>) -> Self {
        Self {
            id: id.into(),
            call_id: call_id.into(),
            value: value.into(),
        }
    }
}
