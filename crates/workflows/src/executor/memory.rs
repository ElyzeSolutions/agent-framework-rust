//! What an executor remembers between messages.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::finite_json;
use agent_framework_core::types::Result;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// A value that belongs to one executor and that a checkpoint keeps, see [`ExecutorBuilder::keep`](crate::ExecutorBuilder::keep).
///
/// All clones are the same value.
#[derive(Debug, Default)]
pub struct Memory<T>(Arc<Mutex<T>>);

impl<T> Clone for Memory<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Memory<T> {
    /// Starts with this value.
    pub fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(value)))
    }

    fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads or changes the value. Do not use the same memory again inside of `change`.
    pub fn with<O>(&self, change: impl FnOnce(&mut T) -> O) -> O {
        change(&mut self.lock())
    }

    /// Replaces the value.
    pub fn set(&self, value: T) {
        *self.lock() = value;
    }

    /// A copy of the value.
    #[must_use]
    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.lock().clone()
    }
}

pub(super) trait Keep: Send + Sync {
    fn save(&self) -> Result<Value>;
    fn restore(&self, value: Value) -> Result<()>;
}

impl<T: Serialize + DeserializeOwned + Send> Keep for Memory<T> {
    fn save(&self) -> Result<Value> {
        Ok(finite_json(&*self.lock())?)
    }

    fn restore(&self, value: Value) -> Result<()> {
        self.set(serde_json::from_value(value)?);
        Ok(())
    }
}
