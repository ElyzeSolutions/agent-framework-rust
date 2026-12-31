//! The form of a message in the container.

use std::fmt::Write;

use agent_framework_core::stored_json;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{JsonMap, Message, Result};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{DataOwner, PartitionKey, Query, Scope, exact};

/// The service keeps numbers with 53 bits. A time in nanoseconds needs more, so neighbours would become equal. Numbers that divide by
/// this one stay exact.
const STEP: i64 = 1024;

/// The JSON of a message on its way to the service.
pub(super) struct Written {
    json: Value,
    exact: JsonMap,
    pub(super) bytes: usize,
}

impl Written {
    pub(super) fn new(message: &Message) -> Result<Self> {
        let json = stored_json(message)?;
        // `stored_json` refuses what is too deep.
        let exact = exact::note(&json).unwrap_or_default();
        let mut bytes = json.to_string().len();
        if !exact.is_empty() {
            bytes += serde_json::to_vec(&exact)?.len();
        }
        Ok(Self { json, exact, bytes })
    }
}

/// The documents of one session and one store.
pub(super) struct Target {
    pub(super) source_id: String,
    pub(super) session_id: String,
    pub(super) owner: Option<DataOwner>,
    pub(super) page_size: Option<u32>,
}

impl Target {
    pub(super) fn partition(&self) -> PartitionKey {
        match &self.owner {
            Some(owner) => owner.partition(&self.session_id),
            None => PartitionKey::new(&self.session_id),
        }
    }

    /// A query that sees only these documents. The partition is one border, and the filter is a second one.
    pub(super) fn query(&self, select: &str, rest: &str) -> Query {
        let filter = self.owner.as_ref().map_or("", |_| DataOwner::FILTER);
        let text = format!(
            "SELECT {select} FROM c WHERE c.session_id = @session_id AND c.source_id = @source_id{filter}{rest}"
        );
        let mut query = Query::new(text, Scope::Partition(self.partition()))
            .with("@session_id", self.session_id.as_str())
            .with("@source_id", self.source_id.as_str());
        query.page_size = self.page_size;
        match &self.owner {
            Some(owner) => owner.add_to(query),
            None => query,
        }
    }

    pub(super) fn document(
        &self,
        id: String,
        sort_key: i64,
        message: &Written,
        ttl: Option<u64>,
    ) -> JsonMap {
        let mut document = JsonMap::new();
        document.insert("id".into(), id.into());
        document.insert("session_id".into(), self.session_id.as_str().into());
        document.insert("sort_key".into(), sort_key.into());
        document.insert("source_id".into(), self.source_id.as_str().into());
        document.insert("message".into(), message.json.clone());
        if !message.exact.is_empty() {
            document.insert(exact::FIELD.into(), message.exact.clone().into());
        }
        if let Some(owner) = &self.owner {
            owner.write_to(&mut document);
        }
        if let Some(ttl) = ttl {
            document.insert("ttl".into(), ttl.into());
        }
        document
    }

    /// The id of the document that comes after another one.
    ///
    /// It depends only on the document before it. So two writers that saw the same end of a conversation use the same id, and the
    /// service lets only one of them win. The place is a part of it: after somebody cleared a conversation, new messages get new ids.
    pub(super) fn next_id(&self, before: Option<&str>, sort_key: Option<i64>) -> String {
        let mut hash = Sha256::new();
        for part in [self.source_id.as_str(), before.unwrap_or_default()] {
            hash.update((part.len() as u64).to_be_bytes());
            hash.update(part.as_bytes());
        }
        hash.update(sort_key.unwrap_or_default().to_be_bytes());
        let hash = hash.finalize();
        let mut id = String::with_capacity(32);
        for byte in hash.iter().take(16) {
            // Writing to a text never fails.
            let _ = write!(id, "{byte:02x}");
        }
        id
    }
}

/// The place of the next document: now, but always after the document before it, also when a clock is wrong.
pub(super) fn next_sort_key(now: i64, before: Option<i64>) -> i64 {
    let now = now / STEP * STEP;
    match before {
        Some(before) => now.max((before / STEP).saturating_add(1).saturating_mul(STEP)),
        None => now,
    }
}

/// A document as a query returns it.
pub(super) struct Stored {
    pub(super) id: String,
    pub(super) etag: Option<String>,
    pub(super) sort_key: Option<i64>,
    pub(super) message: Option<Message>,
}

impl Stored {
    pub(super) const FIELDS: &str = "c.id, c.sort_key, c.message, c.exact_numbers, c._etag";

    pub(super) fn read(document: &Value) -> Self {
        let text = |name| {
            document
                .get(name)
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        Self {
            id: text("id").unwrap_or_default(),
            etag: text("_etag"),
            sort_key: document.get("sort_key").and_then(whole_number),
            message: read_message(document),
        }
    }

    /// True when the document has this message. The JSON counts, because some parts of a message never go into it.
    pub(super) fn has(&self, message: &Message) -> bool {
        let stored = self.message.as_ref().map(serde_json::to_value);
        matches!((stored, serde_json::to_value(message)), (Some(Ok(stored)), Ok(message)) if stored == message)
    }
}

/// The service can write a large number as `1.7e18`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a number outside of the range is no time, and the cast stops at the border"
)]
fn whole_number(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|number| number as i64))
}

/// One damaged document does not make a conversation unreadable.
pub(super) fn read_message(document: &Value) -> Option<Message> {
    let Some(message) = document.get("message").filter(|value| value.is_object()) else {
        tracing::warn!("Skipping Cosmos DB item with non-mapping message payload.");
        return None;
    };
    let message = match document.get(exact::FIELD) {
        None => Message::deserialize(message),
        Some(exact) => {
            let mut message = message.clone();
            exact::bring_back(&mut message, exact);
            Message::deserialize(message)
        }
    };
    message
        .inspect_err(|error| {
            tracing::warn!(error = %log_text(error), "Failed to deserialize message from Cosmos DB item.");
        })
        .ok()
}
