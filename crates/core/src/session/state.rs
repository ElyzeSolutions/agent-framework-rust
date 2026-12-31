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

/// A value as it was loaded, or as the Rust type that somebody set.
enum Form {
    Json(Value),
    Typed(Box<dyn Stored>),
}

/// A value, and the last other type that somebody read it as. So a long history is read one time, and it is written only for a save.
///
/// A type can lose something when it reads a value: a field that it does not know, or the last digits of a number. So a read never
/// takes the place of the value.
struct Slot {
    form: Form,
    view: Option<Box<dyn Any + Send + Sync>>,
}

impl From<Form> for Slot {
    fn from(form: Form) -> Self {
        Self { form, view: None }
    }
}

impl Slot {
    fn to_json(&self, key: &str) -> serde_json::Result<Value> {
        match &self.form {
            Form::Json(value) => Ok(value.clone()),
            Form::Typed(value) => value.as_ref().to_json(key),
        }
    }

    fn read_as<T: StateValue>(&self, key: &str) -> serde_json::Result<T> {
        match &self.form {
            Form::Json(value) => T::deserialize(value),
            Form::Typed(value) => T::deserialize(value.as_ref().to_json(key)?),
        }
    }

    fn is_typed<T: StateValue>(&self) -> bool {
        match &self.form {
            Form::Typed(value) => (value.as_ref() as &dyn Any).is::<T>(),
            Form::Json(_) => false,
        }
    }

    /// The value as this type, only to look at it.
    fn view<T: StateValue>(&mut self, key: &str) -> serde_json::Result<&T> {
        if !self.is_typed::<T>() && !self.view.as_ref().is_some_and(|view| view.is::<T>()) {
            self.view = Some(Box::new(self.read_as::<T>(key)?));
        }
        match &self.form {
            Form::Typed(value) if self.is_typed::<T>() => {
                (value.as_ref() as &dyn Any).downcast_ref()
            }
            _ => self.view.as_ref().and_then(|view| view.downcast_ref()),
        }
        .ok_or_else(wrong_type)
    }

    /// The value as this type, to change it.
    fn typed<T: StateValue>(&mut self, key: &str) -> serde_json::Result<&mut T> {
        let view = self.view.take();
        if !self.is_typed::<T>() {
            let value = match view.and_then(|view| view.downcast::<T>().ok()) {
                Some(view) => view,
                None => Box::new(self.read_as::<T>(key)?),
            };
            self.form = Form::Typed(value);
        }
        match &mut self.form {
            Form::Typed(value) => (value.as_mut() as &mut dyn Any).downcast_mut(),
            Form::Json(_) => None,
        }
        .ok_or_else(wrong_type)
    }
}

fn wrong_type() -> serde_json::Error {
    serde::de::Error::custom("the value has another type")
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
            .map(|(key, value)| (key, Form::Json(value).into()));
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
        let value = slot.view(key).map_err(|error| damaged(key, error))?;
        Ok(Some(value))
    }

    pub(super) fn update<T: StateValue + Default, O>(
        &mut self,
        key: &str,
        change: impl FnOnce(&mut T) -> O,
    ) -> Result<O> {
        let slot = match self.slots.entry(key.to_owned()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(Form::Typed(Box::new(T::default())).into()),
        };
        let value = slot.typed(key).map_err(|error| damaged(key, error))?;
        self.revision += 1;
        Ok(change(value))
    }

    pub(super) fn set<T: StateValue>(&mut self, key: &str, value: T) {
        self.slots
            .insert(key.to_owned(), Form::Typed(Box::new(value)).into());
        self.revision += 1;
    }

    pub(super) fn remove(&mut self, key: &str) -> bool {
        let was_there = self.slots.remove(key).is_some();
        self.revision += u64::from(was_there);
        was_there
    }

    pub(super) fn remove_if<T: StateValue>(
        &mut self,
        key: &str,
        is_wanted: impl FnOnce(&T) -> bool,
    ) -> Result<bool> {
        Ok(self.read(key)?.is_some_and(is_wanted) && self.remove(key))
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
