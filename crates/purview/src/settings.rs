//! Settings of the policy check.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::model::PolicyLocation;

const HOURS_OF_CACHE: u64 = 4;
const CACHE_BYTES: usize = 200 * 1024 * 1024;

/// What the policy check needs to know about your program, and how strict it is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PurviewSettings {
    /// The public name of the application.
    pub app_name: String,
    /// The version of the application.
    pub app_version: Option<String>,
    /// The tenant of the person, as a GUID. The token can say it too, and then the token wins.
    pub tenant_id: Option<String>,
    /// Where the application is, for the rules of a policy. Without it, the id of the application in the token counts.
    pub app_location: Option<PurviewAppLocation>,
    /// The address of Microsoft Graph with its version.
    pub graph_address: String,
    /// What a person gets in place of an answer when a policy forbids the prompt.
    pub blocked_prompt_message: String,
    /// What a person gets when a policy forbids the answer.
    pub blocked_response_message: String,
    /// Lets a run go on when the check failed. The text is then not checked. A missing payment has its own setting.
    pub ignore_failures: bool,
    /// Lets a run go on when the tenant does not pay for Purview.
    pub ignore_payment_required: bool,
    /// How long the scopes of a person stay in the cache.
    pub cache_time: Duration,
    /// The most bytes of the cache in memory.
    pub cache_bytes: usize,
    /// How much work can wait in the background. More is an error.
    pub waiting_jobs: usize,
    /// How much work runs at the same time in the background.
    pub running_jobs: usize,
}

impl PurviewSettings {
    /// The default settings for an application.
    pub fn new(app_name: impl Into<String>) -> Self {
        Self {
            app_name: app_name.into(),
            app_version: None,
            tenant_id: None,
            app_location: None,
            graph_address: "https://graph.microsoft.com/v1.0/".to_owned(),
            blocked_prompt_message: "Prompt blocked by policy".to_owned(),
            blocked_response_message: "Response blocked by policy".to_owned(),
            ignore_failures: false,
            ignore_payment_required: false,
            cache_time: Duration::from_hours(HOURS_OF_CACHE),
            cache_bytes: CACHE_BYTES,
            waiting_jobs: 100,
            running_jobs: 10,
        }
    }

    /// The scope that a token for this Graph needs.
    #[must_use]
    pub fn token_scope(&self) -> String {
        let address = &self.graph_address;
        let rest = address
            .split_once("://")
            .map_or("", |(_, rest)| rest)
            .split(['/', '?', '#'])
            .next();
        let place = rest.unwrap_or_default();
        let host = place.rsplit_once('@').map_or(place, |(_, host)| host);
        // The port is not a part of the scope. An address of IPv6 has colons inside of its brackets.
        let host = match host.rsplit_once(':') {
            Some((name, port)) if !port.contains(']') => name,
            _ => host,
        };
        let host = if host.is_empty() {
            "graph.microsoft.com"
        } else {
            host
        };
        format!("https://{}/.default", host.to_ascii_lowercase())
    }
}

/// What kind of place an application has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PurviewLocationType {
    /// The id of an application in Microsoft Entra.
    Application,
    /// An address.
    Uri,
    /// The name of a domain.
    Domain,
}

/// Where an application is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PurviewAppLocation {
    /// What kind of place it is.
    pub location_type: PurviewLocationType,
    /// The place.
    pub location_value: String,
}

impl PurviewAppLocation {
    /// A place of this kind.
    pub fn new(location_type: PurviewLocationType, location_value: impl Into<String>) -> Self {
        Self {
            location_type,
            location_value: location_value.into(),
        }
    }

    /// The place as Graph writes it.
    #[must_use]
    pub fn policy_location(&self) -> PolicyLocation {
        let name = match self.location_type {
            PurviewLocationType::Application => PolicyLocation::APPLICATION,
            PurviewLocationType::Uri => PolicyLocation::URL,
            PurviewLocationType::Domain => PolicyLocation::DOMAIN,
        };
        PolicyLocation::new(name, &self.location_value)
    }
}
