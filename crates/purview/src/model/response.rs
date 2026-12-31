//! The answers of the service. A field that this version does not know is skipped.

use serde::{Deserialize, Serialize};

use super::{
    DlpAction, ExecutionMode, PolicyLocation, ProtectionScopeActivities, ProtectionScopeState,
    RestrictionAction, or_default,
};

/// What the policies say about a content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ProcessContentResponse {
    /// The id of the answer.
    pub id: Option<String>,
    /// Whether the scopes that the program knows are still right.
    pub protection_scope_state: Option<ProtectionScopeState>,
    /// What must happen.
    #[serde(default, deserialize_with = "or_default")]
    pub policy_actions: Vec<DlpActionInfo>,
    /// What went wrong at the service.
    #[serde(default, deserialize_with = "or_default")]
    pub processing_errors: Vec<ProcessingError>,
    /// The id for the logs of both sides.
    #[serde(skip)]
    pub correlation_id: Option<String>,
}

/// One thing that must happen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DlpActionInfo {
    /// What must happen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<DlpAction>,
    /// How strict a restriction is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restriction_action: Option<RestrictionAction>,
}

impl DlpActionInfo {
    /// True when the content must stop. `restrictAccess` alone does not say so: its restriction can also be a warning.
    #[must_use]
    pub fn is_blocking(&self) -> bool {
        self.action == Some(DlpAction::BLOCK_ACCESS)
            || self.restriction_action == Some(RestrictionAction::BLOCK)
    }
}

/// A failure of the service that did not stop the answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ProcessingError {
    /// The text of the service.
    pub message: Option<String>,
}

/// The scopes of a person.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ProtectionScopesResponse {
    /// The version of the scopes. It goes back with each content.
    pub scope_identifier: Option<String>,
    /// The scopes.
    #[serde(rename = "value", default, deserialize_with = "or_default")]
    pub scopes: Vec<PolicyScope>,
    /// The id for the logs of both sides.
    #[serde(skip)]
    pub correlation_id: Option<String>,
}

/// What one policy is for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct PolicyScope {
    /// The activities.
    #[serde(deserialize_with = "or_default")]
    pub activities: ProtectionScopeActivities,
    /// The places.
    #[serde(deserialize_with = "or_default")]
    pub locations: Vec<PolicyLocation>,
    /// What must happen in each case.
    #[serde(deserialize_with = "or_default")]
    pub policy_actions: Vec<DlpActionInfo>,
    /// When the service must look at a content.
    pub execution_mode: Option<ExecutionMode>,
}

/// The answer to a record.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ContentActivitiesResponse {
    /// Why the record was not written.
    pub error: Option<ErrorDetails>,
    /// The id for the logs of both sides.
    #[serde(skip)]
    pub correlation_id: Option<String>,
}

/// A failure of the service.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetails {
    /// A short code.
    pub code: Option<String>,
    /// The text of the service.
    pub message: Option<String>,
}
