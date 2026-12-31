//! Takes messages out of the conversation, and measures what is left.

use std::collections::HashSet;
use std::io;

use agent_framework_core::types::{Error, JsonMap, Result};
use serde::Serialize;
use serde_json::Value;

use super::Place;

/// The size as JSON, as it is saved.
pub(crate) fn size(value: &impl Serialize) -> Result<u64> {
    struct Count(u64);
    impl io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len() as u64;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, value).map_err(Error::other)?;
    Ok(count.0)
}

/// True when nothing but messages would be lost with this entry. An entry with token counts or a schema stays without its messages.
pub(crate) fn is_bare(entry: &JsonMap) -> bool {
    let is_known = entry
        .get("$type")
        .and_then(Value::as_str)
        .is_some_and(|kind| {
            matches!(
                kind,
                "request" | "response" | "errorResponse" | "compaction"
            )
        });
    let is_plain = |key: &String| {
        matches!(
            key.as_str(),
            "$type" | "correlationId" | "createdAt" | "messages"
        )
    };
    is_known && entry.keys().all(is_plain)
}

/// Takes the messages away, and the entries that are empty after it.
pub(crate) fn remove(history: &mut Vec<Value>, places: &HashSet<Place>) {
    let mut number = 0;
    history.retain_mut(|entry| {
        let own = number;
        number += 1;
        let Some(entry) = entry.as_object_mut() else {
            return true;
        };
        let Some(messages) = entry.get_mut("messages").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = messages.len();
        let mut place = 0;
        messages.retain(|_| {
            place += 1;
            !places.contains(&(own, place - 1))
        });
        let is_emptied = messages.is_empty() && before > 0;
        !(is_emptied && is_bare(entry))
    });
}
