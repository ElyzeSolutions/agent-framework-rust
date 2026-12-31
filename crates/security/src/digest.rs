//! Hashes of JSON values.

use std::fmt::Write as _;

use agent_framework_core::types::JsonMap;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

/// A SHA-256 hash of several values. Two different lists of values never give the same bytes: each value starts with its kind, and
/// each text and list with its length. The order of the keys of an object does not count.
#[derive(Default)]
pub(crate) struct Digest(Sha256);

impl Digest {
    pub(crate) fn value(&mut self, value: &Value) {
        match value {
            Value::Null => self.0.update(b"n"),
            Value::Bool(value) => self.0.update(if *value { b"t" } else { b"f" }),
            // The text of a number shows its kind: `1` and `1.0`, `0.0` and `-0.0`.
            Value::Number(number) => {
                self.0.update(b"d");
                self.text(&number.to_string());
            }
            Value::String(own) => {
                self.0.update(b"s");
                self.text(own);
            }
            Value::Array(items) => {
                self.0.update(b"a");
                self.0.update(items.len().to_be_bytes());
                for item in items {
                    self.value(item);
                }
            }
            Value::Object(own) => self.map(own),
        }
    }

    pub(crate) fn map(&mut self, own: &JsonMap) {
        self.0.update(b"o");
        self.0.update(own.len().to_be_bytes());
        let mut entries: Vec<(&String, &Value)> = own.iter().collect();
        entries.sort_unstable_by_key(|(name, _)| *name);
        for (name, item) in entries {
            self.text(name);
            self.value(item);
        }
    }

    pub(crate) fn text(&mut self, own: &str) {
        self.0.update(own.len().to_be_bytes());
        self.0.update(own);
    }

    pub(crate) fn hex(self) -> String {
        let mut hex = String::new();
        for byte in self.0.finalize() {
            // Writing to a text never fails.
            let _ = write!(hex, "{byte:02x}");
        }
        hex
    }
}
