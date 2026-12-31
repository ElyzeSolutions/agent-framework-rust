//! Values between Python and JSON.

use agent_framework_core::types::JsonMap;
use monty_types::{MontyObject, ObjectRef};
use serde_json::{Number, Value};

/// How deep a value can be.
const MOST_DEPTH: usize = 100;
/// How much a value of the code can weigh. A list can have the same large list many times, so a small one can become very large.
const MOST_WEIGHT: usize = 32 * 1024 * 1024;
/// The weight of a value beside its text.
const ONE: usize = 32;

/// What the values of one question can still weigh.
pub(super) struct Budget(usize);

impl Default for Budget {
    fn default() -> Self {
        Self(MOST_WEIGHT)
    }
}

impl Budget {
    /// A value of the code as JSON. What JSON does not know becomes the text that `str()` gives.
    pub(super) fn json(&mut self, value: ObjectRef<'_>) -> Result<Value, String> {
        self.json_at(value, 0)
    }

    fn json_at(&mut self, value: ObjectRef<'_>, depth: usize) -> Result<Value, String> {
        if depth > MOST_DEPTH {
            return Err("The value has too many levels.".to_owned());
        }
        self.take(ONE)?;
        if let Some(text) = value.as_str() {
            self.take(text.len())?;
            return Ok(text.into());
        }
        if let Some(value) = value.as_bool() {
            return Ok(value.into());
        }
        match value.type_name() {
            "NoneType" => return Ok(Value::Null),
            "int" => {
                if let Some(value) = value.as_int() {
                    return Ok(value.into());
                }
                let text = self.text(value)?;
                return Ok(text.parse::<u64>().map_or(Value::String(text), Value::from));
            }
            // JSON has no `nan` and no `inf`. They become texts.
            "float" => {
                if let Some(value) = value.as_float().and_then(Number::from_f64) {
                    return Ok(value.into());
                }
            }
            "dict" => {
                let mut map = JsonMap::new();
                for (key, value) in value.pairs().unwrap_or_default() {
                    let key = self.text(key)?;
                    map.insert(key, self.json_at(value, depth + 1)?);
                }
                return Ok(map.into_iter().collect());
            }
            _ => {}
        }
        if let Some(items) = value.items() {
            let items = items.into_iter().map(|item| self.json_at(item, depth + 1));
            return items.collect();
        }
        self.text(value).map(Value::String)
    }

    /// The text that `str()` gives.
    fn text(&mut self, value: ObjectRef<'_>) -> Result<String, String> {
        use std::fmt::Write as _;

        let mut text = Text {
            text: String::new(),
            left: self.0,
        };
        if write!(text, "{value}").is_err() {
            return Err(too_large());
        }
        self.take(text.text.len())?;
        Ok(text.text)
    }

    fn take(&mut self, weight: usize) -> Result<(), String> {
        self.0 = self.0.checked_sub(weight).ok_or_else(too_large)?;
        Ok(())
    }
}

fn too_large() -> String {
    "The value is too large.".to_owned()
}

/// A text that ends with an error when it becomes too large.
struct Text {
    text: String,
    left: usize,
}

impl std::fmt::Write for Text {
    fn write_str(&mut self, part: &str) -> std::fmt::Result {
        self.left = self.left.checked_sub(part.len()).ok_or(std::fmt::Error)?;
        self.text.push_str(part);
        Ok(())
    }
}

/// JSON as a value for the code. `None` when it is too deep.
pub(super) fn from_json(value: Value, depth: usize) -> Option<MontyObject> {
    if depth > MOST_DEPTH {
        return None;
    }
    Some(match value {
        Value::Null => MontyObject::none(),
        Value::Bool(value) => MontyObject::bool(value),
        Value::String(text) => MontyObject::string(text),
        Value::Number(number) => {
            if let Some(number) = number.as_i64() {
                MontyObject::int(number)
            } else if let Some(number) = number.as_u64() {
                MontyObject::bigint(number.into())
            } else {
                MontyObject::float(number.as_f64()?)
            }
        }
        Value::Array(items) => {
            let items = items.into_iter().map(|item| from_json(item, depth + 1));
            MontyObject::list(items.collect::<Option<Vec<_>>>()?)
        }
        Value::Object(map) => {
            let pairs = map
                .into_iter()
                .map(|(key, value)| Some((MontyObject::string(key), from_json(value, depth + 1)?)));
            MontyObject::dict(pairs.collect::<Option<Vec<_>>>()?)
        }
    })
}
