//! The proof of the old deployment about the messages that its agent took.

use std::collections::{BTreeMap, HashSet};

use agent_framework_core::types::{JsonMap, Message, Result};
use serde::Deserialize as _;
use serde_json::{Value, json};

use crate::invalid;
use crate::state::check::check_counter;
use crate::state::identity::{message_identity, raw_identity, without_raw};
use crate::state::json::object;

const NAME: &str = "Recorded delivery evidence";

/// How far the agent read the messages of each sender.
pub(super) fn positions(data: &JsonMap) -> Result<BTreeMap<String, i64>> {
    let Some(positions) = data.get("ingestedPositions") else {
        return Ok(BTreeMap::new());
    };
    let positions = object(positions, "Legacy ingestedPositions")?;
    let read = |(sender, position): (&String, &Value)| {
        if sender.trim().is_empty() {
            return Err(invalid(
                "ingestedPositions producer must be a nonblank string.",
            ));
        }
        let position = check_counter(position, "ingested position", 0)?;
        Ok((sender.clone(), position))
    };
    positions.iter().map(read).collect()
}

/// The ids of the messages in the requests of the conversation.
pub(super) fn request_ids(history: &[Value]) -> impl Iterator<Item = &str> {
    let is_request = |entry: &&Value| entry.get("$type").is_some_and(|kind| kind == "request");
    let requests = history.iter().filter(is_request);
    let messages = requests.filter_map(|entry| entry.get("messages")?.as_array());
    let ids = messages
        .flatten()
        .filter_map(|message| message.get("messageId")?.as_str());
    ids.filter(|id| !id.trim().is_empty())
}

/// The notes for the new state.
#[derive(Default)]
pub(super) struct Inputs {
    pub evidence: Option<String>,
    /// For each id the names of its contents, or null when only the id is known.
    pub known: JsonMap,
}

impl Inputs {
    /// Without a list, only the ids are known.
    pub(super) fn of_ids(ids: &[&str]) -> Self {
        let known = ids.iter().map(|id| ((*id).to_owned(), Value::Null));
        Self {
            evidence: None,
            known: known.collect(),
        }
    }

    pub(super) fn read(
        evidence: &Value,
        digest: &str,
        positions: &BTreeMap<String, i64>,
    ) -> Result<Self> {
        let is_known = |fields: &JsonMap| {
            let count = 4 + usize::from(fields.contains_key("messagePositions"));
            fields.len() == count
                && ["sourceDigest", "evidenceId", "complete", "messages"]
                    .iter()
                    .all(|name| fields.contains_key(*name))
        };
        let fields = evidence.as_object().filter(|fields| is_known(fields));
        let fields = fields.ok_or_else(|| {
            invalid(format!(
                "{NAME} requires exactly sourceDigest, evidenceId, complete and messages, with only messagePositions optional."
            ))
        })?;
        let id = envelope(fields, digest, NAME)?;
        let messages = fields.get("messages").and_then(Value::as_array);
        let messages = messages.ok_or_else(|| {
            invalid(format!(
                "{NAME} messages must be a list of complete canonical message objects."
            ))
        })?;
        check_positions(fields.get("messagePositions"), messages.len(), positions)?;
        let mut inputs = Self {
            evidence: Some(id),
            ..Self::default()
        };
        let mut seen = HashSet::new();
        for message in messages {
            inputs.add(message, &mut seen)?;
        }
        Ok(inputs)
    }

    fn add(&mut self, message: &Value, seen: &mut HashSet<(String, String)>) -> Result<()> {
        let message = message.as_object().ok_or_else(|| {
            invalid(format!(
                "{NAME} messages must contain canonical message objects."
            ))
        })?;
        let id = text(message, "message_id", NAME)?;
        text(message, "role", NAME)?;
        if !message.get("contents").is_some_and(Value::is_array) {
            return Err(invalid(format!(
                "{NAME} message contents must be a canonical array."
            )));
        }
        let name = lossless(message).ok_or_else(|| {
            invalid(format!(
                "{NAME} requires lossless complete canonical message inputs."
            ))
        })?;
        if !seen.insert((id.clone(), name.clone())) {
            return Err(invalid(format!(
                "{NAME} contains a duplicate message ID/fingerprint pair."
            )));
        }
        let names = self.known.entry(id).or_insert_with(|| json!([]));
        if let Value::Array(names) = names {
            names.push(name.into());
        }
        Ok(())
    }
}

/// The name of a message by its content. `None`: this program would lose a part of it, so the name would be the one of another message.
fn lossless(raw: &JsonMap) -> Option<String> {
    // The name does not count the objects of a provider, so nobody would see that one is gone.
    let has_raw = || without_raw(raw) != *raw;
    if raw.get("type").is_some_and(|kind| kind != "message") || has_raw() {
        return None;
    }
    let message = Message::deserialize(Value::Object(raw.clone())).ok()?;
    let name = message_identity(&message).ok()?;
    (raw_identity(raw) == name).then_some(name)
}

/// The largest position of each sender in the list must be the one in the state. This finds a wrong list and proves no complete one.
fn check_positions(
    list: Option<&Value>,
    messages: usize,
    positions: &BTreeMap<String, i64>,
) -> Result<()> {
    let Some(list) = list else {
        if positions.is_empty() {
            return Ok(());
        }
        return Err(invalid(format!(
            "{NAME} requires explicit messagePositions for legacy ingestedPositions. Public message IDs do not establish cursor provenance."
        )));
    };
    let list = list.as_array().filter(|list| list.len() == messages);
    let list = list.ok_or_else(|| {
        invalid(format!(
            "{NAME} messagePositions must contain one entry per message."
        ))
    })?;
    let mut largest = BTreeMap::new();
    for place in list.iter().filter(|place| !place.is_null()) {
        let place = place.as_object().filter(|place| {
            place.len() == 2 && place.contains_key("producer") && place.contains_key("position")
        });
        let place = place.ok_or_else(|| {
            invalid(format!(
                "{NAME} messagePositions entries must be null or exactly producer and position."
            ))
        })?;
        let sender = text(
            place,
            "producer",
            "Recorded delivery evidence messagePositions",
        )?;
        let position = place.get("position").and_then(Value::as_i64);
        let position = position.filter(|position| *position >= 0).ok_or_else(|| {
            invalid(format!(
                "{NAME} messagePositions position must be a nonnegative integer, not a boolean."
            ))
        })?;
        let known = largest.entry(sender).or_insert(position);
        *known = position.max(*known);
    }
    if largest == *positions {
        return Ok(());
    }
    Err(invalid(format!(
        "{NAME} workflow producers and maximum positions must match ingestedPositions."
    )))
}

/// Checks what each list has: the state that it is for, and the word that it is complete. Gives its id.
pub(super) fn envelope(fields: &JsonMap, digest: &str, name: &str) -> Result<String> {
    if fields.get("sourceDigest").is_none_or(|own| own != digest) {
        return Err(invalid(format!(
            "{name} sourceDigest does not match the source snapshot."
        )));
    }
    let id = text(fields, "evidenceId", name)?;
    if fields.get("complete") != Some(&Value::Bool(true)) {
        return Err(invalid(format!(
            "{name} requires the explicit complete=True operator assertion."
        )));
    }
    Ok(id)
}

fn text(fields: &JsonMap, field: &str, name: &str) -> Result<String> {
    let text = fields.get(field).and_then(Value::as_str);
    let text = text.filter(|text| !text.trim().is_empty());
    text.map(str::to_owned)
        .ok_or_else(|| invalid(format!("{name} {field} must be a nonblank string.")))
}
