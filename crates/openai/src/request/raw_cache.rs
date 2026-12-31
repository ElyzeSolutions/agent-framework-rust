//! Keeps the JSON text of schemas, so each one is written once and not for every request.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use agent_framework_core::types::Result;
use serde::{Serialize, Serializer};
use serde_json::value::{RawValue, to_raw_value};

/// JSON that is text already. A clone shares the text.
#[derive(Clone)]
pub struct JsonText(Arc<RawValue>);

/// The text can hold the credential of an MCP server.
impl fmt::Debug for JsonText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JsonText({} bytes)", self.get().len())
    }
}

impl JsonText {
    /// Writes a value.
    ///
    /// # Errors
    ///
    /// The value has no JSON form, for example a map with keys that are not texts.
    pub fn new(value: &impl Serialize) -> Result<Self> {
        Ok(Self(Arc::from(to_raw_value(value)?)))
    }

    /// The text.
    #[must_use]
    pub fn get(&self) -> &str {
        self.0.get()
    }
}

impl Serialize for JsonText {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(serializer)
    }
}

/// Fewer entries than this are never worth a search for old ones.
const SMALL: usize = 64;

/// JSON text by the address of its source.
///
/// The cache holds a weak link to each source. The link keeps the address in use, so another source can never have the same one.
#[derive(Debug)]
pub(crate) struct RawCache<T>(Mutex<Entries<T>>);

#[derive(Debug)]
struct Entries<T> {
    known: HashMap<usize, (Weak<T>, JsonText)>,
    /// At this size the cache looks for sources that nobody has any more.
    limit: usize,
}

impl<T> Default for RawCache<T> {
    fn default() -> Self {
        Self(Mutex::new(Entries {
            known: HashMap::new(),
            limit: SMALL,
        }))
    }
}

impl<T> RawCache<T> {
    /// The text for this source. `make` runs when the cache does not have it.
    pub(crate) fn get(
        &self,
        source: &Arc<T>,
        make: impl FnOnce(&T) -> Result<JsonText>,
    ) -> Result<JsonText> {
        let address = Arc::as_ptr(source).addr();
        let lock = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, text)) = lock().known.get(&address) {
            return Ok(text.clone());
        }
        // Two requests at the same time can both write the text. It is the same one.
        let text = make(source)?;
        let mut entries = lock();
        if entries.known.len() >= entries.limit {
            entries
                .known
                .retain(|_, (source, _)| source.strong_count() > 0);
            entries.limit = SMALL.max(entries.known.len() * 2);
        }
        let entry = (Arc::downgrade(source), text.clone());
        entries.known.insert(address, entry);
        Ok(text)
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        let entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        entries.known.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_is_written_once_and_forgotten_after_its_end() {
        let cache = RawCache::<u32>::default();
        let kept = Arc::new(7);
        let write = |number: &u32| JsonText::new(number);
        for _ in 0..3 {
            assert_eq!(cache.get(&kept, write).unwrap().get(), "7");
        }
        for number in 0..1000 {
            let text = cache.get(&Arc::new(number), write).unwrap();
            assert_eq!(text.get(), number.to_string());
        }
        assert!(cache.len() <= SMALL);
        let never = |_: &u32| panic!("written a second time");
        assert_eq!(cache.get(&kept, never).unwrap().get(), "7");
    }
}
