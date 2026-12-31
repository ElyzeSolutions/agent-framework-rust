//! Where each message of a conversation is, and its name.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use crate::invalid;
use crate::state::{Entry, EntryKind, StoredMessage, has_profile};

/// The own name of a message in the conversation, when its public id is missing or not its own.
const HISTORY_ID: &str = "pythonHistoryId";
const HISTORY_IDENTITY: &str = "pythonHistoryIdentity";
const HISTORY_PROFILE: &str = "agent-framework-python.history-identity";

/// The number of the entry, and the number of the message in it.
pub(super) type Place = (usize, usize);

/// A message that the model can get again.
pub(super) struct Placed<'a> {
    pub(super) id: String,
    pub(super) place: Place,
    pub(super) message: StoredMessage<'a>,
    /// The id is new, because the message had none or the one of another message.
    pub(super) is_new_id: bool,
}

/// The names that are in use.
pub(super) struct Names {
    used: HashSet<String>,
    /// Names that a message of this turn brings along. A new name must not take them.
    reserved: HashSet<String>,
}

impl Names {
    /// All ids of a conversation, also of the messages that the model does not get.
    pub(super) fn of<'a>(entries: impl Iterator<Item = Entry<'a>>) -> Self {
        let messages = entries.flat_map(|entry| entry.stored_messages());
        let ids = messages.flat_map(|message| [message.history_id(), message.message_id()]);
        Self {
            used: ids.flatten().map(str::to_owned).collect(),
            reserved: HashSet::new(),
        }
    }

    pub(super) fn has(&self, id: &str) -> bool {
        self.used.contains(id)
    }

    pub(super) fn reserve<'a>(&mut self, ids: impl Iterator<Item = &'a str>) {
        self.reserved.extend(ids.map(str::to_owned));
    }

    pub(super) fn add(&mut self, id: &str) {
        self.used.insert(id.to_owned());
    }

    /// This name, or it with a number when another message has it.
    pub(super) fn free(&mut self, wanted: &str) -> String {
        let mut name = wanted.to_owned();
        let mut number = 0;
        while self.reserved.contains(&name) || !self.used.insert(name.clone()) {
            number += 1;
            name = format!("{wanted}_{number}");
        }
        name
    }
}

/// True when the model can get the messages of this entry again. A failed turn is only for people.
pub(super) fn is_replayable(entry: Entry<'_>) -> bool {
    !matches!(entry.kind(), EntryKind::Error | EntryKind::Unknown)
}

/// The messages that the model can get again. The same conversation gives the same names each time.
///
/// # Errors
///
/// A message needs a name, and another program wrote one in a form that this version does not know.
pub(super) fn placed<'a>(
    entries: impl Iterator<Item = Entry<'a>>,
    names: &mut Names,
) -> Result<Vec<Placed<'a>>> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for (number, entry) in entries
        .enumerate()
        .filter(|(_, entry)| is_replayable(*entry))
    {
        for (index, message) in entry.stored_messages().enumerate() {
            let known = message.history_id().filter(|id| !seen.contains(*id));
            let id = if let Some(id) = known {
                id.to_owned()
            } else {
                check_own(message.json())?;
                let scope = entry.correlation_id().or(entry.created_at());
                let kind = entry.json().get("$type").and_then(Value::as_str);
                let (kind, scope) = (kind.unwrap_or_default(), scope.unwrap_or("undated"));
                names.free(&format!("durable_{kind}_{scope}_{index}"))
            };
            seen.insert(id.clone());
            found.push(Placed {
                is_new_id: known.is_none(),
                id,
                place: (number, index),
                message,
            });
        }
    }
    Ok(found)
}

/// The number of each name in a list of messages.
pub(super) fn by_name<'a>(placed: &'a [Placed<'_>]) -> HashMap<&'a str, usize> {
    let names = placed.iter().enumerate();
    names
        .map(|(number, one)| (one.id.as_str(), number))
        .collect()
}

fn check_own(message: &JsonMap) -> Result<()> {
    let identity = message.get(HISTORY_IDENTITY);
    let is_named = identity.is_some() || message.contains_key(HISTORY_ID);
    if is_named && !has_profile(identity, HISTORY_PROFILE) {
        return Err(invalid(
            "Cannot replace opaque foreign Python history identity metadata.",
        ));
    }
    Ok(())
}

/// Gives a saved message its own name. Its public id stays.
///
/// # Errors
///
/// Another program wrote a name in a form that this version does not know.
pub(super) fn set_name(message: &mut JsonMap, id: &str) -> Result<()> {
    check_own(message)?;
    message.insert(HISTORY_ID.to_owned(), id.into());
    message
        .entry(HISTORY_IDENTITY)
        .or_insert_with(|| json!({"profile": HISTORY_PROFILE, "version": 1}));
    Ok(())
}
