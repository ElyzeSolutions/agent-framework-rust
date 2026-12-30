//! The values of a session.

use std::any::Any;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::finite;

/// A value that a session can keep. Each type with a JSON form is one.
///
/// Keep the keys that your type does not know, for example with `#[serde(flatten)]`: another version can need them.
pub trait StateValue: Serialize + DeserializeOwned + Send + Sync + 'static {}

impl<T: Serialize + DeserializeOwned + Send + Sync + 'static> StateValue for T {}

trait Stored: Any + Send + Sync {
    fn to_json(&self, key: &str) -> serde_json::Result<Value>;
}

impl<T: StateValue> Stored for T {
    fn to_json(&self, key: &str) -> serde_json::Result<Value> {
        finite::to_json(key, self)
    }
}

/// A value as it was loaded, or as the Rust type that somebody asked for. So a long history is read one time, and it is written
/// only for a save.
enum Slot {
    Json(Value),
    Typed(Box<dyn Stored>),
}

impl Slot {
    fn to_json(&self, key: &str) -> serde_json::Result<Value> {
        match self {
            Self::Json(value) => Ok(value.clone()),
            Self::Typed(value) => value.as_ref().to_json(key),
        }
    }

    fn typed<T: StateValue>(&mut self, key: &str) -> serde_json::Result<&mut T> {
        let is_ready = match self {
            Self::Typed(value) => (value.as_ref() as &dyn Any).is::<T>(),
            Self::Json(_) => false,
        };
        if !is_ready {
            let value: T = match &*self {
                Self::Json(value) => T::deserialize(value)?,
                Self::Typed(value) => T::deserialize(value.as_ref().to_json(key)?)?,
            };
            *self = Self::Typed(Box::new(value));
        }
        match self {
            Self::Typed(value) => (value.as_mut() as &mut dyn Any).downcast_mut(),
            Self::Json(_) => None,
        }
        .ok_or_else(|| serde::de::Error::custom("the value has another type"))
    }
}

#[derive(Default)]
pub(super) struct State {
    slots: BTreeMap<String, Slot>,
    revision: u64,
}

impl State {
    pub(super) fn from_json(state: JsonMap) -> Self {
        let slots = state
            .into_iter()
            .map(|(key, value)| (key, Slot::Json(value)));
        Self {
            slots: slots.collect(),
            revision: 0,
        }
    }

    pub(super) fn to_json(&self) -> Result<JsonMap> {
        let write = |(key, slot): (&String, &Slot)| match slot.to_json(key) {
            Ok(value) => Ok((key.clone(), value)),
            Err(error) => Err(unwritable(key, error)),
        };
        self.slots.iter().map(write).collect()
    }

    pub(super) fn read<T: StateValue>(&mut self, key: &str) -> Result<Option<&T>> {
        let Some(slot) = self.slots.get_mut(key) else {
            return Ok(None);
        };
        let value: &mut T = slot.typed(key).map_err(|error| damaged(key, error))?;
        Ok(Some(value))
    }

    pub(super) fn update<T: StateValue + Default, O>(
        &mut self,
        key: &str,
        change: impl FnOnce(&mut T) -> O,
    ) -> Result<O> {
        let slot = match self.slots.entry(key.to_owned()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Slot::Typed(Box::new(T::default()))),
        };
        let value = slot.typed(key).map_err(|error| damaged(key, error))?;
        self.revision += 1;
        Ok(change(value))
    }

    pub(super) fn set<T: StateValue>(&mut self, key: &str, value: T) {
        self.slots
            .insert(key.to_owned(), Slot::Typed(Box::new(value)));
        self.revision += 1;
    }

    pub(super) fn remove(&mut self, key: &str) -> bool {
        let was_there = self.slots.remove(key).is_some();
        self.revision += u64::from(was_there);
        was_there
    }

    pub(super) fn contains(&self, key: &str) -> bool {
        self.slots.contains_key(key)
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn touch(&mut self) {
        self.revision += 1;
    }
}

/// A value with another form is never read as "nothing there": the value can be the record of a tool that ran.
fn damaged(key: &str, error: serde_json::Error) -> Error {
    let text = format!("The session value '{key}' does not have the expected form.");
    Error::new(ErrorKind::Storage, text).with_source(error)
}

/// A value that JSON cannot hold is an error before anything is saved.
fn unwritable(key: &str, error: serde_json::Error) -> Error {
    let text = format!("The session value '{key}' cannot be saved: {error}");
    Error::new(ErrorKind::Storage, text).with_source(error)
}
