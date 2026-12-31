//! Which conversation of an address this is.
//!
//! After a delete, the next conversation has the same address. Only this number tells its turns from the ones of the conversation before
//! it, because a request can come again with the same id, and no two clocks agree. A deleted conversation leaves a state with nothing
//! but its number.

use agent_framework_core::types::Result;
use serde_json::{Value, json};

use super::{EXTENSIONS, SessionState};
use crate::invalid;

/// Beside the data, where each program keeps the fields that it does not know.
const KEY: &str = "agentFrameworkRust.generation";
const VERSION: u64 = 1;

impl SessionState {
    /// The number of conversations that this address had before.
    pub(crate) fn generation(&self) -> Result<u64> {
        let Some(mark) = self.extension(KEY) else {
            return Ok(0);
        };
        let number = mark.get("number").and_then(Value::as_u64);
        let number = number.filter(|_| mark["version"] == VERSION);
        number.ok_or_else(|| {
            // With a wrong number, a new turn could get the notes of an old one.
            invalid(format!(
                "The '{KEY}' metadata is malformed or unsupported. The state was not changed."
            ))
        })
    }

    pub(crate) fn set_generation(&mut self, number: u64) -> Result<()> {
        if number > 0 {
            return self.set_extension(KEY, json!({"version": VERSION, "number": number}));
        }
        if let Some(extensions) = self.0.get_mut(EXTENSIONS).and_then(Value::as_object_mut) {
            extensions.remove(KEY);
        }
        Ok(())
    }

    /// What stays when this conversation is deleted.
    pub(crate) fn deleted(&self) -> Result<Self> {
        let mut next = Self::new();
        next.set_generation(self.generation()?.saturating_add(1))?;
        Ok(next)
    }

    /// Nothing happened in this conversation. Only the mark of the version and the number may be there.
    pub(crate) fn is_unused(&self) -> bool {
        let mut json = self.0.clone();
        json.remove("dafxSchema");
        if let Some(extensions) = json.get_mut(EXTENSIONS).and_then(Value::as_object_mut) {
            extensions.remove(KEY);
            if extensions.is_empty() {
                json.remove(EXTENSIONS);
            }
        }
        json == *Self::new().json()
    }
}
