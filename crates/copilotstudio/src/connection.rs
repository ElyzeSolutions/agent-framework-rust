//! Where an agent of Copilot Studio lives.

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, Result, ShownUri};
use http::Uri;

use crate::StreamLimits;
use crate::client::path_part;

/// The kind of an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum AgentType {
    /// An agent that somebody published.
    #[default]
    Published,
    /// A ready agent of Microsoft.
    Prebuilt,
}

/// The cloud that runs the agent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
#[expect(
    missing_docs,
    reason = "these are the names of Microsoft, and it does not explain them"
)]
pub enum PowerPlatformCloud {
    /// The public cloud.
    #[default]
    Prod,
    FirstRelease,
    Exp,
    Dev,
    Prv,
    Test,
    Preprod,
    Local,
    GovFr,
    Gov,
    High,
    DoD,
    Mooncake,
    Ex,
    Rx,
    /// Another cloud, with the host or the address of its API, for example `api.powerplatform.example`.
    Other(String),
}

impl PowerPlatformCloud {
    fn host(&self) -> Result<&str> {
        Ok(match self {
            Self::Prod | Self::FirstRelease => "api.powerplatform.com",
            Self::Exp => "api.exp.powerplatform.com",
            Self::Dev => "api.dev.powerplatform.com",
            Self::Prv => "api.prv.powerplatform.com",
            Self::Test => "api.test.powerplatform.com",
            Self::Preprod => "api.preprod.powerplatform.com",
            Self::Local => "api.powerplatform.localhost",
            Self::GovFr | Self::Gov => "api.gov.powerplatform.microsoft.us",
            Self::High => "api.high.powerplatform.microsoft.us",
            Self::DoD => "api.appsplatform.us",
            Self::Mooncake => "api.powerplatform.partner.microsoftonline.cn",
            Self::Ex => "api.powerplatform.eaglex.ic.gov",
            Self::Rx => "api.powerplatform.microsoft.scloud",
            Self::Other(address) => {
                let host = address.strip_prefix("https://").unwrap_or(address);
                let host = host.strip_suffix('/').unwrap_or(host);
                let is_host =
                    |letter: char| letter.is_ascii_alphanumeric() || ".-:".contains(letter);
                if host.is_empty() || !host.chars().all(is_host) {
                    return Err(invalid(
                        "The address of the cloud must be a host, or `https://` and a host.",
                    ));
                }
                host
            }
        })
    }

    /// The length of the last part of the id of an environment in the name of its host.
    fn id_end(&self) -> usize {
        match self {
            Self::Prod | Self::FirstRelease => 2,
            _ => 1,
        }
    }
}

/// Where the agent is, and how the client reads its answers.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ConnectionSettings {
    /// The id of the Power Platform environment.
    pub environment_id: String,
    /// The schema name of the agent.
    pub agent_identifier: String,
    /// The cloud.
    pub cloud: PowerPlatformCloud,
    /// The kind of the agent.
    pub agent_type: AgentType,
    /// The connection string that Copilot Studio shows for the agent. The other fields for the place then do not count.
    pub direct_connect_url: Option<String>,
    /// How much and how long the client reads.
    pub limits: StreamLimits,
}

impl ConnectionSettings {
    /// The address of the agent, without the part `conversations`. A transport needs it.
    ///
    /// # Errors
    ///
    /// A value is missing or cannot stand in an address, or the address does not begin with `https://`. The requests have a token, so
    /// `http://` is good only for this machine.
    pub fn address(&self) -> Result<String> {
        if let Some(url) = &self.direct_connect_url {
            return direct(url);
        }
        let mut id: String = self.environment_id.to_lowercase();
        id.retain(|letter| letter != '-');
        let is_plain = id.chars().all(|letter| letter.is_ascii_alphanumeric());
        // The first part must have at least one letter.
        let cut = id
            .len()
            .checked_sub(self.cloud.id_end())
            .filter(|cut| *cut > 0);
        let parts = cut
            .filter(|_| is_plain)
            .and_then(|cut| id.split_at_checked(cut));
        let Some((start, end)) = parts else {
            return Err(invalid(
                "The id of the environment must have letters, digits and `-` only.",
            ));
        };
        let kind = match self.agent_type {
            AgentType::Published => "dataverse-backed",
            AgentType::Prebuilt => "prebuilt",
        };
        let (host, agent) = (self.cloud.host()?, path_part(&self.agent_identifier)?);
        Ok(format!(
            "https://{start}.{end}.environment.{host}/copilotstudio/{kind}/authenticated/bots/{agent}"
        ))
    }

    /// The right that a token for this cloud needs.
    ///
    /// # Errors
    ///
    /// The address of an own cloud is not a host.
    pub fn scope(&self) -> Result<String> {
        Ok(format!("https://{}/.default", self.cloud.host()?))
    }
}

impl fmt::Debug for ConnectionSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let url = self.direct_connect_url.as_deref().map(ShownUri);
        f.debug_struct("ConnectionSettings")
            .field("environment_id", &self.environment_id)
            .field("agent_identifier", &self.agent_identifier)
            .field("cloud", &self.cloud)
            .field("agent_type", &self.agent_type)
            .field("direct_connect_url", &url)
            .field("limits", &self.limits)
            .finish()
    }
}

/// The connection string can end with `conversations`, an id and a query. They go away.
fn direct(url: &str) -> Result<String> {
    let wrong =
        || invalid("The direct connect address must be a complete address with `https://`.");
    let address: Uri = url.parse().map_err(|_| wrong())?;
    let (Some(scheme), Some(authority)) = (address.scheme_str(), address.authority()) else {
        return Err(wrong());
    };
    let is_here = matches!(authority.host(), "localhost" | "127.0.0.1" | "[::1]");
    let is_safe = scheme == "https" || (scheme == "http" && is_here);
    if !is_safe || authority.as_str().contains('@') {
        return Err(wrong());
    }
    let path = address.path();
    let path = path
        .split_once("/conversations")
        .map_or(path, |(before, _)| before);
    let path = path.trim_end_matches('/');
    Ok(format!("{scheme}://{authority}{path}"))
}

fn invalid(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
