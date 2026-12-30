//! The object of a provider behind a value of the framework.

use std::any::Any;
use std::fmt;
use std::sync::Arc;

/// Values that a provider gave, kept as they came.
///
/// They exist only in this process: they are not written to JSON and do not count when two values are compared. A value that was
/// joined from several parts holds all their raw values in order.
#[derive(Clone, Default)]
pub struct Raw(Vec<Arc<dyn Any + Send + Sync>>);

impl Raw {
    /// Holds one value.
    pub fn new<T: Any + Send + Sync>(value: T) -> Self {
        Self(vec![Arc::new(value)])
    }

    /// Holds one value that others hold too.
    #[must_use]
    pub fn shared(value: Arc<dyn Any + Send + Sync>) -> Self {
        Self(vec![value])
    }

    /// The first value of this type.
    #[must_use]
    pub fn get<T: Any>(&self) -> Option<&T> {
        self.0.iter().find_map(|value| value.downcast_ref())
    }

    /// All values of this type, in order.
    pub fn all<T: Any>(&self) -> impl Iterator<Item = &T> {
        self.0.iter().filter_map(|value| value.downcast_ref())
    }

    /// The number of values.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True when the provider gave nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Adds the values of a later part.
    pub fn append(&mut self, mut later: Self) {
        self.0.append(&mut later.0);
    }

    /// Removes all values.
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// Raw values do not count when two values are compared.
impl PartialEq for Raw {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl fmt::Debug for Raw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Raw({})", self.0.len())
    }
}
