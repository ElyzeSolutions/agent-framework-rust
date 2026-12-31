//! A session with its durable address.

use agent_framework_core::Session;
use agent_framework_core::types::{Error, JsonMap, Result};
use serde::ser::Error as _;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::invalid;
use crate::names::{AddressVersion, AgentSessionId};

const ADDRESS: &str = "durable_session_id";
const VERSION: &str = "durable_entity_version";

/// A session of a caller. The conversation itself is in the entity with this address.
///
/// The JSON form is the one of the Python version.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "JsonMap")]
pub struct DurableSession {
    /// The session.
    pub session: Session,
    /// Where the conversation is. An agent sets it at the first run.
    pub address: Option<AgentSessionId>,
}

impl DurableSession {
    /// A new session without an address.
    #[must_use]
    pub fn new() -> Self {
        Self::from(Session::new())
    }

    /// A session for the conversation at this address.
    #[must_use]
    pub fn at(address: AgentSessionId) -> Self {
        Self {
            session: Session::new(),
            address: Some(address),
        }
    }
}

impl Default for DurableSession {
    fn default() -> Self {
        Self::new()
    }
}

impl From<Session> for DurableSession {
    fn from(session: Session) -> Self {
        Self {
            session,
            address: None,
        }
    }
}

impl Serialize for DurableSession {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut saved = serde_json::to_value(&self.session).map_err(S::Error::custom)?;
        if let (Some(map), Some(address)) = (saved.as_object_mut(), &self.address) {
            map.insert(ADDRESS.to_owned(), address.to_string().into());
            if address.version != AddressVersion::V1 {
                map.insert(VERSION.to_owned(), address.version.number().into());
            }
        }
        saved.serialize(serializer)
    }
}

impl TryFrom<JsonMap> for DurableSession {
    type Error = Error;

    fn try_from(mut map: JsonMap) -> Result<Self> {
        let address = map.remove(ADDRESS).filter(|value| !value.is_null());
        let version = match map.remove(VERSION) {
            None => AddressVersion::V1,
            Some(number) => (number.as_u64())
                .and_then(|number| AddressVersion::try_from(number).ok())
                .ok_or_else(|| invalid("Unsupported serialized durable_entity_version."))?,
        };
        let session = Session::deserialize(Value::Object(map))
            .map_err(|error| invalid("The saved session has a wrong form.").with_source(error))?;
        if session.service_id().is_some_and(|id| !id.is_string()) {
            return Err(invalid(
                "durable sessions require service_session_id to be a string when present",
            ));
        }
        let address = match address {
            None => None,
            Some(Value::String(text)) => Some(AgentSessionId::parse(&text, None, Some(version))?),
            Some(_) => {
                return Err(invalid(
                    "durable_session_id must be a string when present in serialized state",
                ));
            }
        };
        Ok(Self { session, address })
    }
}
