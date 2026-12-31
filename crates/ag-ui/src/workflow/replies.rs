//! What a person said in the answer to a question, for the stored conversation.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Content, ContentKind, JsonMap, Message, Result, Role};
use agent_framework_workflows::DataValue;
use serde_json::Value;

use super::outputs::items;
use super::requests::json_of;
use crate::json::{first_text, is_filled};
use crate::messages::{messages_to_json, messages_to_snapshot, protocol_role};
use crate::run::payload::canonical;
use crate::snapshots::known_messages;

/// The messages of the person in the answers. A decision is no message, and an answer never gives a message of somebody else.
pub(super) fn said_in(answers: &[(String, DataValue)]) -> Result<Vec<JsonMap>> {
    let mut said = Vec::new();
    for (_, answer) in answers {
        said.extend(messages_in(answer)?);
    }
    Ok(said)
}

fn messages_in(answer: &DataValue) -> Result<Vec<JsonMap>> {
    if let Some(contents) = contents(answer) {
        let contents: Vec<_> = contents.into_iter().filter(is_shown).collect();
        if contents.is_empty() {
            return Ok(Vec::new());
        }
        return messages_to_snapshot(messages_to_json(&[Message::new(Role::USER, contents)]));
    }
    let messages = match json_of(answer) {
        Value::String(text) if !text.trim().is_empty() => {
            let fields = [("role", "user"), ("content", text.trim())];
            vec![
                fields
                    .map(|(name, value)| (name.to_owned(), value.into()))
                    .into_iter()
                    .collect(),
            ]
        }
        Value::Object(fields) => of_person(fields).into_iter().collect(),
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| match item {
                Value::Object(fields) => of_person(fields),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    messages_to_snapshot(messages)
}

fn contents(answer: &DataValue) -> Option<Vec<Content>> {
    let is_content = |value: &DataValue| value.data_type().to_string() == "content";
    if is_content(answer) {
        return Some(vec![answer.get()?]);
    }
    let items = items(answer).filter(|items| items.iter().all(is_content))?;
    items.iter().map(DataValue::get).collect()
}

/// Texts and media. A call, a result or a decision could become a control of a later run.
fn is_shown(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::Text(_) | ContentKind::Uri(_) | ContentKind::Data(_)
    )
}

/// A message of the person with only the fields that a message of a person has.
fn of_person(mut fields: JsonMap) -> Option<JsonMap> {
    let is_decision = ["approved", "accepted", "functionCall", "function_call"]
        .iter()
        .any(|name| fields.contains_key(*name));
    if is_decision || fields.get("role").is_none_or(|role| role != "user") {
        return None;
    }
    let mut message = JsonMap::from_iter([("role".to_owned(), "user".into())]);
    if let Some(id) = first_text(&fields, &["id", "message_id"]) {
        message.insert("id".to_owned(), id.into());
    }
    if let Some(name) = fields.remove("name") {
        message.insert("name".to_owned(), name);
    }
    let content = fields.remove("content").filter(is_filled);
    let contents = fields.remove("contents").filter(Value::is_array);
    if let Some(content) = content.or(contents) {
        message.insert("content".to_owned(), content);
    }
    Some(message)
}

/// The messages in `said` that the conversation does not have yet.
///
/// `sent` are the messages of the request, and `stored` those before it. A client can send what the person said two times: as a message
/// and as the answer, with two ids. Each message of this request stands for one answer. A message of an earlier turn does not: a person can say
/// "yes" two times.
pub(super) fn only_new(
    said: Vec<JsonMap>,
    known: &[JsonMap],
    stored: &[JsonMap],
    sent: Vec<JsonMap>,
) -> Result<Vec<JsonMap>> {
    let id_of = |message: &JsonMap| first_text(message, &["id"]);
    let mut ids: HashSet<String> = known.iter().filter_map(id_of).collect();
    let same: HashSet<String> = said
        .iter()
        .filter_map(id_of)
        .filter(|id| ids.contains(id))
        .collect();
    let mut left: HashMap<String, usize> = HashMap::new();
    for message in this_turn(stored, sent)? {
        if !id_of(&message).is_some_and(|id| same.contains(&id)) {
            *left.entry(words_of(&message)).or_default() += 1;
        }
    }
    Ok(said
        .into_iter()
        .filter(|message| {
            let id = id_of(message);
            if id.as_ref().is_some_and(|id| ids.contains(id)) {
                return false;
            }
            if let Some(count) = left.get_mut(&words_of(message)).filter(|count| **count > 0) {
                *count -= 1;
                return false;
            }
            ids.extend(id);
            true
        })
        .collect())
}

/// The messages of the client without those that are stored.
fn this_turn(stored: &[JsonMap], sent: Vec<JsonMap>) -> Result<Vec<JsonMap>> {
    if stored.is_empty() || sent.is_empty() {
        return messages_to_snapshot(sent);
    }
    let known = known_messages(stored, &sent)?;
    let ids: HashSet<String> = stored
        .iter()
        .filter_map(|message| first_text(message, &["id"]))
        .collect();
    let is_new =
        |message: &JsonMap| !first_text(message, &["id"]).is_some_and(|id| ids.contains(&id));
    messages_to_snapshot(sent.into_iter().skip(known).filter(is_new).collect())
}

/// The role and the content. Two messages with the same ones say the same.
fn words_of(message: &JsonMap) -> String {
    let role = protocol_role(message.get("role"));
    let content = message.get("content").cloned().unwrap_or_default();
    canonical(&JsonMap::from_iter([
        ("role".to_owned(), role.into()),
        ("content".to_owned(), content),
    ]))
}
