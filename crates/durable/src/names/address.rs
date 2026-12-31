//! The address of a conversation.

use std::fmt;

use agent_framework_core::types::Result;
use durabletask::EntityId;

use crate::invalid;

/// The start of each name that this framework gives to the scheduler.
pub const PREFIX: &str = "dafx-";

/// The generation of an address. A new generation keeps new sessions apart from the workers of an older program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
#[non_exhaustive]
pub enum AddressVersion {
    /// `dafx-<name>`.
    #[default]
    V1,
    /// `dafx-v2-<name>`.
    V2,
}

impl AddressVersion {
    /// The number in saved data.
    #[must_use]
    pub fn number(self) -> u64 {
        match self {
            Self::V1 => 1,
            Self::V2 => 2,
        }
    }

    /// The start of each name of this generation.
    #[must_use]
    pub fn prefix(self) -> &'static str {
        match self {
            Self::V1 => PREFIX,
            Self::V2 => "dafx-v2-",
        }
    }

    /// The name for the scheduler. A name that looks like one of another generation is taken as it is.
    ///
    /// # Errors
    ///
    /// The name is empty.
    pub fn name(self, name: &str) -> Result<String> {
        if name.is_empty() {
            return Err(invalid("Durable logical names must be nonempty strings."));
        }
        Ok(format!("{}{name}", self.prefix()))
    }
}

impl TryFrom<u64> for AddressVersion {
    type Error = agent_framework_core::types::Error;

    fn try_from(number: u64) -> Result<Self> {
        match number {
            1 => Ok(Self::V1),
            2 => Ok(Self::V2),
            _ => Err(invalid("Unsupported DAFX entity address version.")),
        }
    }
}

/// The address of one conversation with one agent: `@<agent>@<key>`.
///
/// The key is visible in the scheduler, in its dashboard and in logs. Use a random one, not the name or the address of a person.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct AgentSessionId {
    /// The name of the agent.
    pub name: String,
    /// The key of the conversation.
    pub key: String,
    /// The generation of the address.
    pub version: AddressVersion,
}

impl AgentSessionId {
    /// An address of the first generation.
    pub fn new(name: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            key: key.into(),
            version: AddressVersion::V1,
        }
    }

    /// An address with a new random key.
    pub fn random(name: impl Into<String>) -> Self {
        Self::new(name, uuid::Uuid::new_v4().simple().to_string())
    }

    /// The same conversation in another generation.
    #[must_use]
    pub fn with_version(mut self, version: AddressVersion) -> Self {
        self.version = version;
        self
    }

    /// The address, when it is one of this agent. The scheduler does not look at the case of a name.
    pub(crate) fn checked_for(self, agent: &str) -> Result<Self> {
        if self.name.to_lowercase() == agent.to_lowercase() {
            return Ok(self);
        }
        Err(invalid(format!(
            "The session belongs to the agent '{}' and not to '{agent}'. Two agents cannot use one session.",
            self.name
        )))
    }

    /// The name of the entity in the scheduler.
    ///
    /// # Errors
    ///
    /// The agent has no name.
    pub fn entity_name(&self) -> Result<String> {
        self.version.name(&self.name)
    }

    /// The entity in the scheduler.
    ///
    /// # Errors
    ///
    /// The agent has no name, or a name with an `@`.
    pub fn entity(&self) -> Result<EntityId> {
        let name = self.entity_name()?;
        EntityId::new(&name, &self.key)
            .map_err(|_| invalid("The name of a durable agent must have no '@'."))
    }

    /// Reads an address.
    ///
    /// With `agent`, a text without an address is the key of a conversation with this agent, and the name in an address gives way
    /// to it. Without `version`, `dafx-v2-<name>` is the second generation, unless exactly this is the name of `agent`.
    ///
    /// # Errors
    ///
    /// The text is no address and there is no `agent`, or its generation is unknown or not `version`.
    pub fn parse(text: &str, agent: Option<&str>, version: Option<AddressVersion>) -> Result<Self> {
        let address = text.strip_prefix('@').and_then(|rest| rest.split_once('@'));
        let Some((name, key)) = address else {
            // The text can be a private key of a program, so the error does not show it.
            let agent = agent.ok_or_else(|| {
                invalid("Invalid agent session ID format: expected @name@key, or a key with the name of an agent.")
            })?;
            return Ok(Self::new(agent, text).with_version(version.unwrap_or_default()));
        };
        let is_old_name =
            version == Some(AddressVersion::V1) || (version.is_none() && agent == Some(name));
        let found = if is_old_name { None } else { versioned(name) };
        let (found, name) = match found {
            Some((number, name)) => (AddressVersion::try_from(number)?, name),
            None => (version.unwrap_or_default(), name),
        };
        if version.is_some_and(|version| version != found) {
            return Err(invalid(
                "Serialized DAFX entity address version does not match its metadata.",
            ));
        }
        Ok(Self::new(agent.unwrap_or(name), key).with_version(found))
    }
}

/// The parts of `dafx-v<number>-<name>`. A number that is too large is an unknown generation.
fn versioned(name: &str) -> Option<(u64, &str)> {
    let (number, name) = name.strip_prefix("dafx-v")?.split_once('-')?;
    let is_number = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    (is_number && !name.is_empty()).then(|| (number.parse().unwrap_or(u64::MAX), name))
}

impl fmt::Display for AgentSessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The first generation shows the name alone, as each older program wrote it.
        match self.version {
            AddressVersion::V1 => write!(f, "@{}@{}", self.name, self.key),
            AddressVersion::V2 => write!(f, "@{}{}@{}", self.version.prefix(), self.name, self.key),
        }
    }
}
