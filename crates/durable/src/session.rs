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
/// Where a session keeps its address. So a session that went through code that knows nothing about this crate still has it.
pub(crate) const PLACE: &str = "durable_address";

/// A session of a caller. The conversation itself is in the entity with this address.
///
/// The address is in the state of the session, so each copy of the session knows it. The JSON form is the one of the Python version.
#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "JsonMap")]
pub struct DurableSession {
    /// The session. Give it to a run.
    pub session: Session,
}

/// The address as it is in the state of a session.
#[derive(Clone, Serialize, Deserialize)]
struct Place {
    id: String,
    version: u64,
}

impl Place {
    fn new(address: &AgentSessionId) -> Self {
        Self {
            id: address.to_string(),
            version: address.version.number(),
        }
    }

    fn read(&self) -> Result<AgentSessionId> {
        let version = AddressVersion::try_from(self.version)?;
        AgentSessionId::parse(&self.id, None, Some(version))
    }
}

impl DurableSession {
    /// A new session without an address. The first run gives it one.
    #[must_use]
    pub fn new() -> Self {
        Self::from(Session::new())
    }

    /// A session for the conversation at this address.
    #[must_use]
    pub fn at(address: &AgentSessionId) -> Self {
        let session = Self::new();
        session.set_address(address);
        session
    }

    /// Where the conversation is. `None`: no agent ran with the session.
    ///
    /// # Errors
    ///
    /// The session has something else in the place of the address.
    pub fn address(&self) -> Result<Option<AgentSessionId>> {
        let place = self.session.get::<Option<Place>>(PLACE)?;
        place.flatten().map(|place| place.read()).transpose()
    }

    /// Moves the session to the conversation at this address.
    pub fn set_address(&self, address: &AgentSessionId) {
        self.session.set(PLACE, Place::new(address));
    }

    /// The address, or this new one. Two runs at the same time get the same address.
    pub(crate) fn address_or(&self, new: &AgentSessionId) -> Result<AgentSessionId> {
        let place = self.session.update(PLACE, |place: &mut Option<Place>| {
            place.get_or_insert_with(|| Place::new(new)).clone()
        })?;
        place.read()
    }
}

impl Default for DurableSession {
    fn default() -> Self {
        Self::new()
    }
}

impl From<Session> for DurableSession {
    fn from(session: Session) -> Self {
        Self { session }
    }
}

impl Serialize for DurableSession {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut saved = serde_json::to_value(&self.session).map_err(S::Error::custom)?;
        let address = self.address().map_err(S::Error::custom)?;
        if let (Some(map), Some(address)) = (saved.as_object_mut(), address) {
            if let Some(state) = map.get_mut("state").and_then(Value::as_object_mut) {
                state.remove(PLACE);
            }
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
            // The text of the error can have a part of the session.
            .map_err(|_| invalid("The saved session has a wrong form."))?;
        if session.service_id().is_some_and(|id| !id.is_string()) {
            return Err(invalid(
                "durable sessions require service_session_id to be a string when present",
            ));
        }
        let session = Self::from(session);
        match address {
            None => {}
            Some(Value::String(text)) => {
                session.set_address(&AgentSessionId::parse(&text, None, Some(version))?);
            }
            Some(_) => {
                return Err(invalid(
                    "durable_session_id must be a string when present in serialized state",
                ));
            }
        }
        Ok(session)
    }
}
