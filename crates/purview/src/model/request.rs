//! The three requests.

use serde::Serialize;
use uuid::Uuid;

use super::{
    AppMetadata, ContentToProcess, DeviceMetadata, PolicyLocation, PolicyPivotProperty,
    ProtectionScopeActivities,
};

/// Asks whether a content is allowed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ProcessContentRequest {
    /// The content.
    #[serde(rename = "contentToProcess")]
    pub content: ContentToProcess,
    /// The person.
    pub user_id: String,
    /// The tenant of the person.
    pub tenant_id: String,
    /// The id for the logs of both sides. The client makes one when it is empty.
    #[serde(skip)]
    pub correlation_id: String,
    /// The answer must say what the policies decided. It is a header.
    #[serde(skip)]
    pub process_inline: bool,
    /// The scopes that the program knows. It is a header.
    #[serde(skip)]
    pub scope_identifier: Option<String>,
}

impl ProcessContentRequest {
    /// A request for a person.
    pub fn new(
        content: ContentToProcess,
        user_id: impl Into<String>,
        tenant_id: impl Into<String>,
    ) -> Self {
        Self {
            content,
            user_id: user_id.into(),
            tenant_id: tenant_id.into(),
            correlation_id: String::new(),
            process_inline: false,
            scope_identifier: None,
        }
    }
}

/// Asks which policies are for a person and a place.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ProtectionScopesRequest {
    /// The person.
    pub user_id: String,
    /// The tenant of the person.
    pub tenant_id: String,
    /// What the person wants to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activities: Option<ProtectionScopeActivities>,
    /// Where the person wants to do it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub locations: Vec<PolicyLocation>,
    /// How the service groups its answer.
    #[serde(rename = "pivotOn", skip_serializing_if = "Option::is_none")]
    pub pivot_on: Option<PolicyPivotProperty>,
    /// The device of the person.
    #[serde(rename = "deviceMetadata", skip_serializing_if = "Option::is_none")]
    pub device_metadata: Option<DeviceMetadata>,
    /// The program that asks.
    #[serde(
        rename = "integratedAppMetadata",
        skip_serializing_if = "Option::is_none"
    )]
    pub integrated_app_metadata: Option<AppMetadata>,
    /// The id for the logs of both sides. The client makes one when it is empty.
    #[serde(skip)]
    pub correlation_id: String,
}

impl ProtectionScopesRequest {
    /// A request for a person.
    pub fn new(user_id: impl Into<String>, tenant_id: impl Into<String>) -> Self {
        Self {
            user_id: user_id.into(),
            tenant_id: tenant_id.into(),
            activities: None,
            locations: Vec::new(),
            pivot_on: None,
            device_metadata: None,
            integrated_app_metadata: None,
            correlation_id: String::new(),
        }
    }
}

/// Tells the service what happened with a content that no policy is for.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ContentActivitiesRequest {
    /// The id of this record.
    pub id: String,
    /// The person.
    pub user_id: String,
    /// The tenant of the person.
    #[serde(skip)]
    pub tenant_id: String,
    /// The scopes that the program knows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_identifier: Option<String>,
    /// The content.
    #[serde(rename = "contentMetadata")]
    pub content: ContentToProcess,
    /// The id for the logs of both sides. The client makes one when it is empty.
    #[serde(skip)]
    pub correlation_id: String,
}

impl ContentActivitiesRequest {
    /// A record with a new id.
    pub fn new(
        content: ContentToProcess,
        user_id: impl Into<String>,
        tenant_id: impl Into<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            user_id: user_id.into(),
            tenant_id: tenant_id.into(),
            scope_identifier: None,
            content,
            correlation_id: String::new(),
        }
    }
}

/// The same content for a record.
impl From<ProcessContentRequest> for ContentActivitiesRequest {
    fn from(request: ProcessContentRequest) -> Self {
        let mut record = Self::new(request.content, request.user_id, request.tenant_id);
        record.correlation_id = request.correlation_id;
        record
    }
}
