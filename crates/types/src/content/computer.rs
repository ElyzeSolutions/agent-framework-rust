//! The model uses a computer. The host does the actions.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Content;

/// A check that a person or the host must confirm.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SafetyCheck {
    /// The id of the check.
    pub id: String,
    /// A short code.
    #[serde(default)]
    pub code: Option<String>,
    /// What to look at.
    #[serde(default)]
    pub message: Option<String>,
}

/// The model wants actions on a computer.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ComputerCall {
    /// The id that links the call with its result.
    pub call_id: String,
    /// The call tells what happened. Nobody must do the actions.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub informational_only: bool,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The actions in their order, as the provider gave them.
    pub actions: Vec<Value>,
    /// Checks that wait for a confirmation. Nothing here confirms them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_safety_checks: Option<Vec<SafetyCheck>>,
    /// The id of the provider for this item.
    pub id: String,
}

/// The screen after the actions.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ComputerResult {
    /// The id of the call.
    pub call_id: String,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// An image: data, an address, or a file at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<Box<Content>>,
    /// The checks that a person or the host confirmed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acknowledged_safety_checks: Option<Vec<SafetyCheck>>,
    /// The id of the provider for this item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}
