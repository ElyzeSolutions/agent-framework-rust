//! A whole answer.

use std::fmt;

use agent_framework_core::types::{AgentResponse, ContinuationToken, Error, JsonMap, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::canonical::snapshot_digest;
use super::super::check::check_response;
use super::message::{message_to_shared, messages_to_core};
use super::{Names, Owner, has_profile, pack, unpack, usage_to_core, usage_to_shared};
use crate::invalid;

const TOKEN_ENCODING: &str = "pythonContinuationEncoding";
const TOKEN_PROFILE: &str = "agent-framework-python.continuation";

const NAMES: &Names = &[
    ("messages", "messages"),
    ("value", "value"),
    ("usage_details", "usage"),
    ("created_at", "createdAt"),
    ("response_id", "responseId"),
    ("agent_id", "agentId"),
    ("finish_reason", "finishReason"),
    ("continuation_token", "continuationToken"),
    ("additional_properties", "extensionData"),
];

/// An answer in the form that all languages share.
///
/// It keeps the saved JSON, so a field that this version does not know is still there when it is saved again. `Debug` shows no text.
#[derive(Clone, PartialEq)]
pub struct StoredResponse(JsonMap);

impl StoredResponse {
    /// Takes an answer. `value` is the structured answer, when the caller asked for one.
    ///
    /// # Errors
    ///
    /// The answer has an id, a count or a time that the shared form does not allow.
    pub fn new(response: &AgentResponse, value: Option<Value>) -> Result<Self> {
        let Value::Object(mut core) = serde_json::to_value(response).map_err(Error::other)? else {
            return Err(invalid("An answer must be a JSON object."));
        };
        if let Some(value) = value {
            core.insert("value".to_owned(), value);
        }
        Self::from_core(core)
    }

    /// Names this answer. Another answer to the same request has another one.
    pub(crate) fn digest(&self) -> String {
        snapshot_digest(&self.0)
    }

    /// Takes an answer in the JSON of the framework, for example one that came through the scheduler.
    ///
    /// # Errors
    ///
    /// The JSON is no answer of the framework, or the shared form does not allow it.
    pub fn from_core(mut core: JsonMap) -> Result<Self> {
        if core.get("type") != Some(&Value::from("agent_response")) {
            return Err(invalid(
                "Dictionary inputs must be canonical Core agent_response snapshots, not shared JSON.",
            ));
        }
        core.remove("raw_representation");
        core.remove("response_format");
        let messages = match core.remove("messages") {
            None => Vec::new(),
            Some(Value::Array(messages)) => messages,
            Some(_) => return Err(invalid("Expected a JSON array in a terminal response.")),
        };
        let mut shared = pack(core, NAMES);
        let messages = messages.into_iter().map(|message| match message {
            Value::Object(message) => message_to_shared(message).map(Value::Object),
            _ => Err(invalid("Expected a JSON object in a terminal response.")),
        });
        shared.insert("messages".to_owned(), messages.collect::<Result<_>>()?);
        if let Some(usage) = shared.get_mut("usage") {
            *usage = usage_to_shared(usage)?;
        }
        if let Some(token) = shared.get_mut("continuationToken") {
            if !token.is_object() {
                return Err(invalid("A continuation token must be a JSON object."));
            }
            *token = STANDARD.encode(token.to_string()).into();
            let encoding = json!({"profile": TOKEN_PROFILE, "version": 1, "format": "json"});
            shared.insert(TOKEN_ENCODING.to_owned(), encoding);
        }
        Self::from_json(shared)
    }

    /// Takes the saved JSON.
    ///
    /// # Errors
    ///
    /// A known field has a wrong value.
    pub fn from_json(shared: JsonMap) -> Result<Self> {
        check_response(&shared)?;
        Ok(Self(shared))
    }

    /// The saved JSON.
    #[must_use]
    pub fn json(&self) -> &JsonMap {
        &self.0
    }

    /// The saved JSON.
    #[must_use]
    pub fn into_json(self) -> JsonMap {
        self.0
    }

    /// The structured answer. JSON `null` is a value; no value is another thing.
    #[must_use]
    pub fn value(&self) -> Option<&Value> {
        self.0.get("value")
    }

    /// The bytes of a token that another program wrote. This version cannot continue with it.
    ///
    /// # Errors
    ///
    /// The token is not valid.
    pub fn foreign_token(&self) -> Result<Option<Vec<u8>>> {
        match self.token()? {
            Token::Foreign(bytes) => Ok(Some(bytes)),
            Token::None | Token::Ours(_) => Ok(None),
        }
    }

    fn token(&self) -> Result<Token> {
        let Some(text) = self.0.get("continuationToken").and_then(Value::as_str) else {
            return Ok(Token::None);
        };
        let bytes =
            (STANDARD.decode(text)).map_err(|_| invalid("Invalid base64 continuationToken."))?;
        let encoding = self.0.get(TOKEN_ENCODING);
        let is_ours = has_profile(encoding, TOKEN_PROFILE)
            && encoding.is_some_and(|encoding| encoding["format"] == "json");
        if !is_ours {
            return Ok(Token::Foreign(bytes));
        }
        match serde_json::from_slice::<unique::UniqueMap>(&bytes) {
            Ok(token) => Ok(Token::Ours(token.0)),
            Err(_) => Err(invalid(
                "Invalid JSON dictionary in the recognized Python continuation profile.",
            )),
        }
    }

    /// The answer for a program. It has a token only when this version wrote it.
    ///
    /// # Errors
    ///
    /// A part has no form that this version can read.
    pub fn response(&self) -> Result<AgentResponse> {
        let mut core = unpack(&self.0, NAMES)?;
        for name in ["value", "messages", "continuation_token"] {
            core.remove(name);
        }
        core.insert("type".to_owned(), "agent_response".into());
        if let Some(usage) = self.0.get("usage") {
            core.insert("usage_details".to_owned(), usage_to_core(usage)?);
        }
        let mut response = AgentResponse::deserialize(Value::Object(core)).map_err(|_| {
            // The text of the error can have a part of the answer.
            invalid("A stored answer has no form that this program can read.")
        })?;
        response.messages = messages_to_core(&self.0, Owner::Answer)?;
        if let Token::Ours(token) = self.token()? {
            response.continuation_token = Some(ContinuationToken(token));
        }
        Ok(response)
    }
}

impl fmt::Debug for StoredResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let messages = self.0.get("messages").and_then(Value::as_array);
        f.debug_struct("StoredResponse")
            .field("messages", &messages.map_or(0, Vec::len))
            .field("has_value", &self.value().is_some())
            .finish_non_exhaustive()
    }
}

enum Token {
    None,
    Ours(JsonMap),
    Foreign(Vec<u8>),
}

/// A JSON object in which each key comes once. With two, two programs could read two different tokens.
mod unique {
    use std::fmt;

    use agent_framework_core::types::JsonMap;
    use serde::de::{Deserialize, Deserializer, Error, MapAccess, Visitor};
    use serde_json::Value;

    pub(super) struct UniqueMap(pub(super) JsonMap);

    impl<'de> Deserialize<'de> for UniqueMap {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Reader;
            impl<'de> Visitor<'de> for Reader {
                type Value = UniqueMap;

                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("an object with different keys")
                }

                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<UniqueMap, A::Error> {
                    let mut found = JsonMap::new();
                    while let Some((key, value)) = map.next_entry::<String, Value>()? {
                        if found.insert(key, value).is_some() {
                            return Err(A::Error::custom("two equal keys"));
                        }
                    }
                    Ok(UniqueMap(found))
                }
            }
            deserializer.deserialize_map(Reader)
        }
    }
}
