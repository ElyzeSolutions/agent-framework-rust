//! What Mem0 remembers.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

/// One thing that Mem0 remembers.
#[derive(Debug, Clone, PartialEq)]
pub struct Memory(pub JsonMap);

impl Memory {
    /// The id. A service can also give a number.
    #[must_use]
    pub fn id(&self) -> Option<String> {
        match self.0.get("id")? {
            Value::Null => None,
            Value::String(id) => Some(id.clone()),
            other => Some(other.to_string()),
        }
    }

    /// The text.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.0.get("memory")?.as_str()
    }

    /// Reads the answer of a search. It is a list, or an object with the list in `results`. The answer `None` has another form.
    pub(crate) fn read_all(answer: Value) -> Option<Vec<Self>> {
        let list = match answer {
            Value::Null => return Some(Vec::new()),
            Value::Array(list) => list,
            Value::Object(mut answer) => match answer.remove("results")? {
                Value::Array(list) => list,
                _ => return None,
            },
            _ => return None,
        };
        let memories = list.into_iter().filter_map(|item| match item {
            Value::Object(item) => Some(Self(item)),
            _ => None,
        });
        Some(memories.collect())
    }
}
