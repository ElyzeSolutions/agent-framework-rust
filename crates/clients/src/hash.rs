//! The key of an entry in a cache.

use std::fmt::Write;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// A hash of this JSON. The order of the keys of an object does not matter.
pub(crate) fn hash_of(value: &Value) -> String {
    let mut hash = Sha256::new();
    feed(&mut hash, value);
    hex(hash)
}

/// A hash of this text.
pub(crate) fn hash_of_text(text: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(text);
    hex(hash)
}

fn hex(hash: Sha256) -> String {
    let bytes = hash.finalize();
    bytes
        .iter()
        .fold(String::with_capacity(64), |mut key, byte| {
            // Writing to a `String` cannot fail.
            let _ = write!(key, "{byte:02x}");
            key
        })
}

/// Gives the JSON text to the hash, with sorted keys. No copy of a long conversation is necessary.
fn feed(hash: &mut Sha256, value: &Value) {
    match value {
        Value::Array(items) => {
            hash.update(b"[");
            for item in items {
                feed(hash, item);
                hash.update(b",");
            }
            hash.update(b"]");
        }
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by_key(|(name, _)| *name);
            hash.update(b"{");
            for (name, value) in entries {
                hash.update(Value::from(name.as_str()).to_string());
                hash.update(b":");
                feed(hash, value);
                hash.update(b",");
            }
            hash.update(b"}");
        }
        scalar => hash.update(scalar.to_string()),
    }
}
