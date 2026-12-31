//! Writing the conversation, and the notes about messages that the agent took already.

use std::collections::HashSet;
use std::fmt::{self, Write as _};

use agent_framework_core::types::{AgentResponse, Error, JsonMap, Message, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize as _;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::json::{array, object};
use super::shared::{has_profile, message_to_shared, usage_to_shared};
use super::{SessionState, data};
use crate::{RunRequest, invalid, time};

const INGESTION: &str = "pythonIngestion";
const INGESTION_PROFILE: &str = "agent-framework-python.ingestion";

/// The fields of the saved form. A message of the framework with one of them could change what the state says.
const RESERVED: [&str; 7] = [
    "originalMessageId",
    "messageId",
    "authorName",
    "createdAt",
    "extensionData",
    "pythonHistoryId",
    "pythonHistoryIdentity",
];

/// Names a message by its content: the same message has the same name after a restart and in Python.
///
/// # Errors
///
/// The message has no JSON form.
pub fn message_identity(message: &Message) -> Result<String> {
    let Value::Object(message) = serde_json::to_value(message).map_err(Error::other)? else {
        return Err(invalid("A message must be a JSON object."));
    };
    Ok(raw_identity(&message))
}

/// [`message_identity`] for a message in its JSON form.
fn raw_identity(message: &JsonMap) -> String {
    let text = canonical(&Value::Object(message.clone()));
    hex(&Sha256::digest(text))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing into a text cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// JSON without spaces and with sorted keys, for a digest.
fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut fields: Vec<_> = map.iter().collect();
            fields.sort_by_key(|(key, _)| *key);
            let fields = fields
                .into_iter()
                .map(|(key, value)| format!("{}:{}", Value::from(key.as_str()), canonical(value)));
            format!("{{{}}}", fields.collect::<Vec<_>>().join(","))
        }
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(canonical).collect();
            format!("[{}]", items.join(","))
        }
        other => other.to_string(),
    }
}

/// The entry of a request. `now` is its time when the caller gave none.
fn request_entry(
    request: &RunRequest,
    messages: Vec<JsonMap>,
    now: DateTime<Utc>,
) -> Result<JsonMap> {
    let at = time::write(request.created_at.unwrap_or(now));
    let mut entry = entry("request", &request.correlation_id, &at, messages)?;
    entry.insert("responseType".to_owned(), request.answer_as.as_str().into());
    if let Some(format) = &request.response_format {
        entry.insert(
            "responseSchema".to_owned(),
            crate::request::write_format(format),
        );
    }
    if let Some(id) = &request.orchestration_id {
        entry.insert("orchestrationId".to_owned(), id.as_str().into());
    }
    Ok(entry)
}

/// The messages of a request: its context, or its text.
fn request_messages(request: &RunRequest) -> Result<Vec<JsonMap>> {
    if let Some(context) = &request.context_messages {
        for message in context {
            check_core_message(message)?;
        }
        return Ok(context.clone());
    }
    let mut message = Message::user(request.message.as_str());
    message.role = request.role.clone();
    core_message(&message).map(|message| vec![message])
}

fn check_core_message(message: &JsonMap) -> Result<()> {
    if let Some(name) = RESERVED.iter().find(|name| message.contains_key(**name)) {
        return Err(invalid(format!(
            "Core message contains reserved durable fields: {name}."
        )));
    }
    let Some(contents) = message.get("contents") else {
        return Ok(());
    };
    let has_type = |content: &Value| {
        let kind = content.get("type").and_then(Value::as_str);
        kind.is_some_and(|kind| !kind.is_empty())
    };
    if array(contents, "contents")?.iter().all(has_type) {
        return Ok(());
    }
    Err(invalid(
        "Core contents must be objects with a non-empty type.",
    ))
}

fn core_message(message: &Message) -> Result<JsonMap> {
    match serde_json::to_value(message).map_err(Error::other)? {
        Value::Object(message) => Ok(message),
        _ => Err(invalid("A message must be a JSON object.")),
    }
}

/// The entry of an answer.
fn response_entry(id: &str, response: &AgentResponse, now: DateTime<Utc>) -> Result<JsonMap> {
    // A time of the provider that nobody can read must not lose the answer.
    let own = response.created_at.as_deref().and_then(time::read);
    let at = time::write(own.unwrap_or(now));
    let messages = response.messages.iter().map(core_message);
    let mut entry = entry("response", id, &at, messages.collect::<Result<_>>()?)?;
    if let Some(usage) = &response.usage_details {
        let usage = serde_json::to_value(usage).map_err(Error::other)?;
        entry.insert("usage".to_owned(), usage_to_shared(&usage)?);
    }
    if !response.additional_properties.is_empty() {
        let properties = response.additional_properties.clone();
        entry.insert("extensionData".to_owned(), properties.into());
    }
    Ok(entry)
}

fn entry(kind: &str, id: &str, at: &str, messages: Vec<JsonMap>) -> Result<JsonMap> {
    let messages = messages.into_iter().map(|message| {
        let mut message = message_to_shared(message)?;
        // The time of the message is the one of its entry. A provider can have an own one.
        message.entry("createdAt").or_insert_with(|| at.into());
        Ok(Value::Object(message))
    });
    let messages: Value = messages.collect::<Result<_>>()?;
    match json!({"$type": kind, "correlationId": id, "createdAt": at, "messages": messages}) {
        Value::Object(entry) => Ok(entry),
        _ => Err(invalid("An entry must be a JSON object.")),
    }
}

/// The messages of a request that the agent did not take before.
#[derive(Clone, PartialEq)]
pub struct NewMessages {
    messages: Vec<JsonMap>,
    /// The id and the [`message_identity`] of each message with an id.
    notes: Vec<(String, String)>,
}

impl NewMessages {
    /// The messages in the JSON of the framework.
    #[must_use]
    pub fn json(&self) -> &[JsonMap] {
        &self.messages
    }

    /// The messages.
    ///
    /// # Errors
    ///
    /// A message has no form that this program can read.
    pub fn messages(&self) -> Result<Vec<Message>> {
        let read = |message: &JsonMap| {
            Message::deserialize(Value::Object(message.clone())).map_err(|error| {
                invalid("A message of the request has a wrong form.").with_source(error)
            })
        };
        self.messages.iter().map(read).collect()
    }
}

impl fmt::Debug for NewMessages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewMessages")
            .field("messages", &self.messages.len())
            .finish_non_exhaustive()
    }
}

impl SessionState {
    /// Adds an entry at the end of the conversation.
    ///
    /// # Errors
    ///
    /// The entry has a field that the saved form does not allow.
    pub fn push(&mut self, entry: JsonMap) -> Result<()> {
        self.change(|data| {
            let history = data
                .get_mut("conversationHistory")
                .and_then(Value::as_array_mut);
            let history =
                history.ok_or_else(|| invalid("conversationHistory must be an array."))?;
            history.push(entry.into());
            Ok(())
        })
    }

    /// The messages of a request without the ones that the agent took before.
    ///
    /// A message is known by its id in [`RunRequest::context_message_ids`], or by its own id, together with its content. So a second
    /// delivery of a message has no effect, and a new text under an old id is a new message.
    ///
    /// # Errors
    ///
    /// A message has a wrong form, or this program cannot read the notes about the older messages.
    pub fn new_messages(&self, request: &RunRequest) -> Result<NewMessages> {
        let mut new = NewMessages {
            messages: Vec::new(),
            notes: Vec::new(),
        };
        if request.context_messages.is_none() {
            new.messages = request_messages(request)?;
            return Ok(new);
        }
        let known = self.taken_messages()?;
        let mut batch = HashSet::new();
        for (index, message) in request_messages(request)?.into_iter().enumerate() {
            let ids = request.context_message_ids.as_ref();
            let id = match ids {
                Some(ids) => ids.get(index).map(String::as_str),
                None => message.get("message_id").and_then(Value::as_str),
            };
            if let Some(id) = id.filter(|id| !id.trim().is_empty()) {
                let note = (id.to_owned(), raw_identity(&message));
                let is_known =
                    known
                        .and_then(|known| known.get(id))
                        .is_some_and(|known| match known {
                            Value::Array(identities) => {
                                identities.iter().any(|known| *known == note.1)
                            }
                            // An older program noted only the id.
                            _ => true,
                        });
                if is_known || !batch.insert(note.clone()) {
                    continue;
                }
                new.notes.push(note);
            }
            new.messages.push(message);
        }
        Ok(new)
    }

    /// Adds a request to the conversation and notes its messages. `now` is its time when the caller gave none.
    ///
    /// # Errors
    ///
    /// The request has a value that the saved form does not allow.
    pub fn add_request(
        &mut self,
        request: &RunRequest,
        new: &NewMessages,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let entry = request_entry(request, new.messages.clone(), now)?;
        let mut state = self.clone();
        state.push(entry)?;
        state.note(&new.notes)?;
        *self = state;
        Ok(())
    }

    /// Adds an answer to the conversation. `now` is its time when the provider gave none.
    ///
    /// # Errors
    ///
    /// The answer has a value that the saved form does not allow.
    pub fn add_response(
        &mut self,
        correlation_id: &str,
        response: &AgentResponse,
        now: DateTime<Utc>,
    ) -> Result<()> {
        self.push(response_entry(correlation_id, response, now)?)
    }

    fn taken_messages(&self) -> Result<Option<&JsonMap>> {
        let Some(profile) = data(&self.0).get(INGESTION) else {
            return Ok(None);
        };
        if !has_profile(Some(profile), INGESTION_PROFILE) {
            // With notes that this program cannot read, a message could run twice.
            return Err(invalid(
                "Writing requires a supported Python ingestion profile; opaque bookkeeping cannot be ignored.",
            ));
        }
        let messages = profile.get("messages").unwrap_or(&Value::Null);
        let messages = object(messages, "pythonIngestion.messages")?;
        if messages
            .iter()
            .all(|(id, known)| !id.trim().is_empty() && is_identities(known))
        {
            return Ok(Some(messages));
        }
        Err(invalid(
            "pythonIngestion.messages requires nonblank IDs and unique SHA-256 lists or identity markers.",
        ))
    }

    fn note(&mut self, messages: &[(String, String)]) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        let mut known = self.taken_messages()?.cloned().unwrap_or_default();
        for (id, identity) in messages {
            let entry = known.entry(id.as_str()).or_insert_with(|| json!([]));
            if let Value::Array(identities) = entry
                && !identities.iter().any(|known| known == identity)
            {
                identities.push(identity.as_str().into());
            }
        }
        self.change(|data| {
            let profile = json!({"profile": INGESTION_PROFILE, "version": 1});
            let profile = data.entry(INGESTION).or_insert(profile);
            if let Some(profile) = profile.as_object_mut() {
                profile.insert("messages".to_owned(), known.into());
            }
            Ok(())
        })
    }
}

fn is_identities(value: &Value) -> bool {
    let Value::Array(identities) = value else {
        return value.is_null();
    };
    let is_digest = |value: &Value| {
        let hex = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        (value.as_str()).is_some_and(|text| text.len() == 64 && text.bytes().all(hex))
    };
    let different: HashSet<_> = identities.iter().filter_map(Value::as_str).collect();
    !identities.is_empty()
        && identities.iter().all(is_digest)
        && different.len() == identities.len()
}
