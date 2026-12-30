//! Gives random values stable names. `README.md` lists every rule.

use std::collections::BTreeMap;

use serde_json::Value;

/// Replaces random ids by names in the order of their first use, and times by `<time>`.
///
/// The same id gets the same name everywhere, so a wrong link between a call and its result stays visible.
#[must_use]
pub fn normalize(outcome: &Value) -> Value {
    let mut names = Names::default();
    names.value("value", outcome)
}

/// Fields of the session that hold a time of this machine, or a time that a run took.
const TIME_FIELDS: [&str; 3] = ["elapsed_seconds", "paused_at", "start_time"];

#[derive(Debug, Default)]
struct Names {
    /// The random id and its name.
    ids: BTreeMap<String, String>,
    /// How many ids each field gave a name to.
    counts: BTreeMap<String, usize>,
}

impl Names {
    /// `field` is the name of the closest object field. It becomes a part of the name.
    fn value(&mut self, field: &str, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(self.text(field, text)),
            Value::Array(entries) => entries
                .iter()
                .map(|entry| self.value(field, entry))
                .collect::<Vec<_>>()
                .into(),
            Value::Object(object) => {
                let entries = object.iter().map(|(key, entry)| {
                    let entry = self.value(key, entry);
                    (self.text("key", key), entry)
                });
                Value::Object(entries.collect())
            }
            Value::Number(_) if TIME_FIELDS.contains(&field) => Value::from("<time>"),
            other => other.clone(),
        }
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
