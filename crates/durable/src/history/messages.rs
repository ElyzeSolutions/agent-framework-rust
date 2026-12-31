//! New messages of a turn on their way into the state.

use agent_framework_core::types::{JsonMap, Message, Result};

use super::clean;
use super::places::{Names, set_name};
use super::summary::covered;
use crate::state::{core_message, message_to_shared};

/// Where new messages go, for their names.
pub(super) struct Batch<'a> {
    /// `request`, `response` or `compaction`.
    pub(super) kind: &'a str,
    pub(super) turn: &'a str,
    /// The number of this batch in its turn.
    pub(super) number: usize,
}

/// A new message in the saved form.
pub(super) struct Stored {
    pub(super) json: JsonMap,
    pub(super) id: String,
}

impl Batch<'_> {
    /// The saved form with a name of its own. A message without an id, or with the id of another message, gets a new name.
    pub(super) fn store(
        &self,
        index: usize,
        message: &Message,
        names: &mut Names,
    ) -> Result<Stored> {
        let mut message = message.clone();
        clean(&mut message);
        let mut json = message_to_shared(core_message(&message)?)?;
        let own = message.message_id.as_deref().filter(|id| !id.is_empty());
        if let Some(id) = own.filter(|id| !names.has(id)) {
            names.add(id);
            let id = id.to_owned();
            return Ok(Stored { json, id });
        }
        let start = if own.is_some() {
            "durable_revision"
        } else {
            "durable"
        };
        let Self { kind, turn, number } = self;
        let id = names.free(&format!("{start}_{kind}_{turn}_{number}_{index}"));
        // The links of a summary name public ids, so it gets a new one.
        if *kind == "compaction" && (own.is_none() || covered(&message)?.is_some()) {
            json.insert("messageId".to_owned(), id.as_str().into());
        } else {
            set_name(&mut json, &id)?;
        }
        Ok(Stored { json, id })
    }
}
