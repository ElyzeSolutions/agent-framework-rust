//! The form of a note in the container.

use std::fmt::Write as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_durable::journal::{JournalNote, TurnKey};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::PartitionKey;
use crate::limits::DOCUMENT_BYTES;

/// Marks the documents of this store, so that others can be in the same container.
pub(super) const KIND: &str = "durable_turn_notes";

/// Where the note about a turn is. The names of the program can have each character and each length, and the service cannot take all of
/// them. They can also be private.
pub(super) struct Place {
    pub(super) session: String,
    pub(super) id: String,
}

impl Place {
    pub(super) fn of(key: &TurnKey) -> Self {
        Self {
            session: hash(&key.session),
            id: hash(&key.turn),
        }
    }

    pub(super) fn partition(&self) -> PartitionKey {
        PartitionKey::new(self.session.as_str())
    }
}

pub(super) fn hash(text: &str) -> String {
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        let _ = write!(hash, "{byte:02x}");
    }
    hash
}

/// Seconds since 1970, with milliseconds.
pub(super) fn seconds(time: SystemTime) -> f64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    Duration::new(since.as_secs(), since.subsec_millis() * 1_000_000).as_secs_f64()
}

/// The document of a note.
pub(super) fn write(place: &Place, note: JournalNote) -> Result<JsonMap> {
    // The service counts from its own clock, in full seconds. It takes no zero, and no more than 31 bits.
    let rest = note.expires.duration_since(SystemTime::now());
    let rest = rest.unwrap_or_default().as_secs().saturating_add(1);
    let rest = rest.min(i32::MAX.unsigned_abs().into());
    let mut document = JsonMap::new();
    let fields: [(&str, Value); 6] = [
        ("id", place.id.as_str().into()),
        ("session", place.session.as_str().into()),
        ("kind", KIND.into()),
        ("expires", seconds(note.expires).into()),
        ("ttl", rest.into()),
        ("text", note.text.into()),
    ];
    document.extend(fields.map(|(name, value)| (name.to_owned(), value)));
    let bytes = serde_json::to_vec(&document)?.len();
    if bytes > DOCUMENT_BYTES {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            format!(
                "The notes about a durable turn have {bytes} bytes, and a document in Azure Cosmos DB can have {DOCUMENT_BYTES}. Let \
                 the tools keep large results in another place, and give the model only their names."
            ),
        ));
    }
    Ok(document)
}

/// A document that is deleted in the same batch.
pub(super) fn empty(session: &str, id: &str) -> JsonMap {
    let fields = [("id", id), ("session", session), ("kind", KIND)];
    let fields = fields.map(|(name, value)| (name.to_owned(), value.into()));
    fields.into_iter().collect()
}

pub(super) fn text(document: &Value) -> Option<&str> {
    document.get("text")?.as_str()
}

pub(super) fn unreadable() -> Error {
    Error::new(
        ErrorKind::Storage,
        "Azure Cosmos DB gave something that is no note about a durable turn.",
    )
}
