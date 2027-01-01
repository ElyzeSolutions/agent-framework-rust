//! Values in a checkpoint, without a loss.
//!
//! A number of a formula is a decimal with up to 28 digits, and a number with a fraction in JSON is a floating point number with about
//! 17. A number that JSON would change is `{"$number": "…"}` in a
//! checkpoint. A record of an author with such a name gets one more `$`, so it comes back as it was.

use serde_json::Value as Json;

use crate::value::{Number, Record, Value};

const NUMBER: &str = "$number";

/// True for `$number`, `$$number` and so on.
fn is_marked(name: &str) -> bool {
    name.starts_with('$') && name.trim_start_matches('$') == "number"
}

/// The saved form of a value.
pub(super) fn save(value: &Value) -> Json {
    match value {
        Value::Number(number) => {
            let json = number.to_json();
            let loaded = Number::from_json(&json);
            // A decimal that comes back as a floating point number counts in another way: `0.1 + 0.2` is no longer `0.3`.
            if loaded.is_float() == number.is_float() && loaded == *number {
                return json.into();
            }
            serde_json::json!({NUMBER: number.to_string()})
        }
        Value::Record(record) => {
            let fields = record.iter().map(|(name, value)| {
                let mark = if is_marked(name) { "$" } else { "" };
                (format!("{mark}{name}"), save(value))
            });
            Json::Object(fields.collect())
        }
        Value::Table(rows) => rows.iter().map(save).collect(),
        value => value.to_json(),
    }
}

/// The value of its saved form.
pub(super) fn load(json: &Json) -> Value {
    match json {
        Json::Object(fields) => {
            let exact = fields.get(NUMBER).and_then(Json::as_str);
            if let Some(number) = exact.and_then(Number::parse) {
                return number.into();
            }
            let fields = fields.iter().map(|(name, value)| {
                let own = name.strip_prefix('$').filter(|own| is_marked(own));
                (own.unwrap_or(name), load(value))
            });
            let mut record = Record::new();
            for (name, value) in fields {
                record.insert(name, value);
            }
            record.into()
        }
        Json::Array(rows) => Value::Table(rows.iter().map(load).collect()),
        json => json.into(),
    }
}
