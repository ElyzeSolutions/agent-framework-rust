//! What goes to the service and what comes back, with the names of Microsoft Graph.

mod activities;
mod content;
mod names;
mod request;
mod response;

pub use activities::ProtectionScopeActivities;
pub use content::{
    AccessedResource, ActivityMetadata, AppMetadata, ContentEntry, ContentEntryKind,
    ContentToProcess, ConversationDetails, DeviceMetadata, OperatingSystem, Participant,
    PolicyLocation, ProtectedAppMetadata, PurviewContent,
};
pub use names::{
    Activity, DlpAction, ExecutionMode, PolicyPivotProperty, ProtectionScopeState,
    RestrictionAction,
};
pub use request::{ContentActivitiesRequest, ProcessContentRequest, ProtectionScopesRequest};
pub use response::{
    ContentActivitiesResponse, DlpActionInfo, ErrorDetails, PolicyScope, ProcessContentResponse,
    ProcessingError, ProtectionScopesResponse,
};

use serde::{Deserialize, Deserializer};

/// Graph can write `null` for a value that is not there.
fn or_default<'de, T, D>(deserializer: D) -> Result<T, D::Error>
where
    T: Deserialize<'de> + Default,
    D: Deserializer<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}
