//! Gives random values stable names. `README.md` lists every rule.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::compare::ORDERED_FIELDS;

/// Replaces random ids by names in the order of their first use, times by `<time>` and hashes of random ids by
/// `<fingerprint>`.
///
/// The same id gets the same name everywhere, so a wrong link between a call and its result stays visible.
#[must_use]
pub fn normalize(outcome: &Value) -> Value {
    let mut names = Names::default();
    names.value("value", outcome)
}

/// Fields that hold a time of this machine, or a time that a run or a tool took.
const TIME_FIELDS: [&str; 5] = [
    "agent_framework.function.invocation.duration",
    "elapsed_seconds",
    "gen_ai.response.time_to_first_chunk",
    "paused_at",
    "start_time",
];

#[derive(Debug, Default)]
struct Names {
    /// The random id and its name.
    ids: BTreeMap<String, String>,
    /// How many ids each field gave a name to.
    counts: BTreeMap<String, usize>,
    /// The messages of the closest stored history hold a random id, so the hash of these messages is random too.
    random_history: bool,
    /// The order of the keys counts here.
    ordered: bool,
}

impl Names {
    /// `field` is the name of the closest object field. It becomes a part of the name.
    fn value(&mut self, field: &str, value: &Value) -> Value {
        match value {
            Value::String(_) if field == "fingerprint" && self.random_history => {
                Value::from("<fingerprint>")
            }
            Value::String(text) => Value::String(self.text(field, text)),
            Value::Array(entries) => entries
                .iter()
                .map(|entry| self.value(field, entry))
                .collect::<Vec<_>>()
                .into(),
            Value::Object(object) => {
                let outer = self.random_history;
                if let Some(messages) = object.get("messages") {
                    self.random_history = holds_uuid(messages);
                }
                let named = self.object(object);
                self.random_history = outer;
                Value::Object(named)
            }
            Value::Number(_) if TIME_FIELDS.contains(&field) => Value::from("<time>"),
            other => other.clone(),
        }
    }

    /// Sorts the keys where their order does not count, because Python writes some of them in the order of a set.
    fn object(&mut self, object: &Map<String, Value>) -> Map<String, Value> {
        let mut entries: Vec<(&String, &Value)> = object.iter().collect();
        if !self.ordered {
            entries.sort_by_key(|(key, _)| *key);
        }
        let named = entries.into_iter().map(|(key, entry)| {
            let outer = self.ordered;
            self.ordered |= ORDERED_FIELDS.contains(&key.as_str());
            let entry = self.value(key, entry);
            self.ordered = outer;
            (self.text("key", key), entry)
        });
        named.collect()
    }

    fn text(&mut self, field: &str, text: &str) -> String {
        let mut result = String::with_capacity(text.len());
        let mut rest = text;
        while let Some((start, length)) = find_uuid(rest) {
            let (before, tail) = rest.split_at(start);
            let (id, after) = tail.split_at(length);
            result.push_str(before);
            result.push_str(&self.name(field, id));
            rest = after;
        }
        result.push_str(rest);
        result
    }

    fn name(&mut self, field: &str, id: &str) -> String {
        if let Some(name) = self.ids.get(id) {
            return name.clone();
        }
        let count = self.counts.entry(field.to_owned()).or_default();
        *count += 1;
        let name = format!("<{field}-{count}>");
        self.ids.insert(id.to_owned(), name.clone());
        name
    }
}

fn holds_uuid(value: &Value) -> bool {
    match value {
        Value::String(text) => find_uuid(text).is_some(),
        Value::Array(entries) => entries.iter().any(holds_uuid),
        Value::Object(object) => object.values().any(holds_uuid),
        _ => false,
    }
}

/// Finds the first random UUID: 32 hexadecimal digits, with hyphens or without. Returns its start and its length.
fn find_uuid(text: &str) -> Option<(usize, usize)> {
    let mut after_digit = false;
    for (start, character) in text.char_indices() {
        if character.is_ascii_hexdigit() && !after_digit {
            for length in [36, 32] {
                let next = text.as_bytes().get(start + length);
                let candidate = text.get(start..start + length);
                if candidate.is_some_and(is_uuid) && !next.is_some_and(u8::is_ascii_hexdigit) {
                    return Some((start, length));
                }
            }
        }
        after_digit = character.is_ascii_hexdigit();
    }
    None
}

fn is_uuid(text: &str) -> bool {
    text.bytes().enumerate().all(|(position, byte)| {
        let hyphen = text.len() == 36 && matches!(position, 8 | 13 | 18 | 23);
        if hyphen {
            byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}
