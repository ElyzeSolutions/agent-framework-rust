//! How to reach a service.

use agent_framework_core::Secret;
use agent_framework_core::types::Result;

use super::reader::{Part, Source};
use super::{from_value, show_only};

/// How to reach a service.
#[derive(Clone, PartialEq, Default)]
pub struct ConnectionDefinition {
    /// The way to sign in.
    pub authentication_mode: Option<String>,
    /// What the connection is for.
    pub usage_description: Option<String>,
    /// The kind of the connection with its fields.
    pub kind: ConnectionKind,
}

/// The kinds of connections.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConnectionKind {
    /// A connection that the program has under a name.
    Reference {
        /// The name.
        name: Option<String>,
        /// What the connection points at.
        target: Option<String>,
    },
    /// A service with an address.
    Remote {
        /// The name of the connection in its project.
        name: Option<String>,
        /// The address.
        endpoint: Option<String>,
    },
    /// A service with a key.
    ApiKey {
        /// The address.
        endpoint: Option<String>,
        /// The key.
        key: Option<Secret>,
    },
    /// A service without sign-in.
    Anonymous {
        /// The address.
        endpoint: Option<String>,
    },
    /// Another kind. Nothing here can use it.
    Other(String),
}

impl Default for ConnectionKind {
    fn default() -> Self {
        Self::Other(String::new())
    }
}

impl ConnectionKind {
    /// The kind as a word.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Reference { .. } => "reference",
            Self::Remote { .. } => "remote",
            Self::ApiKey { .. } => "key",
            Self::Anonymous { .. } => "anonymous",
            Self::Other(kind) => kind,
        }
    }

    /// The address, when the kind has one.
    #[must_use]
    pub fn endpoint(&self) -> Option<&str> {
        match self {
            Self::Remote { endpoint, .. }
            | Self::ApiKey { endpoint, .. }
            | Self::Anonymous { endpoint } => endpoint.as_deref().filter(|text| !text.is_empty()),
            Self::Reference { .. } | Self::Other(_) => None,
        }
    }
}

impl std::fmt::Debug for ConnectionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

show_only!(ConnectionDefinition: kind);
from_value!(ConnectionDefinition);

impl Part for ConnectionDefinition {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let kind = fields.kind();
        let kind = match kind.strip_suffix("connection").unwrap_or(&kind) {
            "reference" => ConnectionKind::Reference {
                name: fields.name()?,
                target: fields.text("target")?,
            },
            "remote" => ConnectionKind::Remote {
                name: fields.name()?,
                endpoint: fields.text("endpoint")?,
            },
            "key" | "apikey" => {
                let key = fields.text("key")?.filter(|key| !key.is_empty());
                let other = fields.text("apiKey")?;
                ConnectionKind::ApiKey {
                    endpoint: fields.text("endpoint")?,
                    key: key.or(other).map(Secret::from),
                }
            }
            "anonymous" => ConnectionKind::Anonymous {
                endpoint: fields.text("endpoint")?,
            },
            _ => ConnectionKind::Other(fields.text("kind")?.unwrap_or_default()),
        };
        let connection = Self {
            authentication_mode: fields.text("authenticationMode")?,
            usage_description: fields.text("usageDescription")?,
            kind,
        };
        fields.finish();
        Ok(connection)
    }
}
