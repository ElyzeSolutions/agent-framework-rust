//! A value together with its type descriptor.

use std::any::Any as StdAny;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::finite_json;
use agent_framework_core::types::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{DataType, WorkflowData};

/// A value on its way through a workflow.
///
/// Inside one process it holds the Rust value, so a handler gets exactly what another one sent. In a checkpoint it is JSON, and it
/// is read when a handler asks for it.
#[derive(Clone)]
pub struct DataValue {
    kind: DataType,
    held: Held,
}

#[derive(Clone)]
enum Held {
    Rust(Arc<dyn Rust>),
    Json(Arc<Value>),
    /// The collected messages of a fan-in. Each one keeps its own type.
    Items(Arc<Vec<DataValue>>),
}

trait Rust: Send + Sync {
    fn as_any(&self) -> &dyn StdAny;
    fn json(&self) -> Result<Value>;
}

impl<T: WorkflowData> Rust for T {
    fn as_any(&self) -> &dyn StdAny {
        self
    }

    fn json(&self) -> Result<Value> {
        Ok(finite_json(self)?)
    }
}

impl DataValue {
    /// Holds a value.
    pub fn new<T: WorkflowData>(value: T) -> Self {
        value.into_value()
    }

    pub(super) fn hold<T: WorkflowData>(value: T) -> Self {
        Self {
            kind: T::data_type(),
            held: Held::Rust(Arc::new(value)),
        }
    }

    /// Holds plain JSON. Each handler that can read this JSON takes it.
    #[must_use]
    pub fn json(value: Value) -> Self {
        Self::typed_json(DataType::Any, value)
    }

    /// Holds the JSON of a value whose type is known.
    #[must_use]
    pub fn typed_json(kind: DataType, value: Value) -> Self {
        Self {
            kind,
            held: Held::Json(Arc::new(value)),
        }
    }

    /// Collects values to one list.
    #[must_use]
    pub fn list(items: Vec<Self>) -> Self {
        let mut kinds: Vec<DataType> = Vec::new();
        for item in &items {
            if !kinds.contains(&item.kind) {
                kinds.push(item.kind.clone());
            }
        }
        let item = match (kinds.pop(), kinds.is_empty()) {
            (Some(only), true) => only,
            (Some(last), false) => {
                kinds.push(last);
                DataType::OneOf(kinds)
            }
            (None, _) => DataType::Any,
        };
        Self {
            kind: DataType::list(item),
            held: Held::Items(Arc::new(items)),
        }
    }

    /// The type of the value.
    #[must_use]
    pub fn data_type(&self) -> &DataType {
        &self.kind
    }

    /// The value as this type, if it is one. JSON is read, a Rust value is copied.
    #[must_use]
    pub fn get<T: WorkflowData>(&self) -> Option<T> {
        T::from_value(self)
    }

    /// The Rust value without a copy. A value from a checkpoint gives nothing here; [`DataValue::get`] reads it.
    #[must_use]
    pub fn downcast_ref<T: WorkflowData>(&self) -> Option<&T> {
        match &self.held {
            Held::Rust(value) => value.as_ref().as_any().downcast_ref(),
            Held::Json(_) | Held::Items(_) => None,
        }
    }

    /// True when a handler for this type can take the value.
    #[must_use]
    pub fn is<T: WorkflowData>(&self) -> bool {
        self.downcast_ref::<T>().is_some() || self.get::<T>().is_some()
    }

    /// The value when it is exactly of this type. Plain JSON has no type, so it gives nothing.
    pub(crate) fn exact<T: WorkflowData>(&self) -> Option<T> {
        (self.kind == T::data_type()).then(|| self.get()).flatten()
    }

    /// The collected messages of a fan-in. Each one keeps its own type. Every other value gives nothing.
    #[must_use]
    pub fn items(&self) -> Option<&[Self]> {
        match &self.held {
            Held::Items(items) => Some(items),
            Held::Rust(_) | Held::Json(_) => None,
        }
    }

    /// Reads the value: first as it is, then through JSON.
    pub(super) fn read<T: WorkflowData>(&self) -> Option<T> {
        if let Some(value) = self.downcast_ref::<T>() {
            return Some(value.clone());
        }
        if !self.kind.can_fit(&T::data_type()) {
            return None;
        }
        serde_json::from_value(self.to_json().ok()?).ok()
    }

    /// The value as JSON, without its type.
    ///
    /// # Errors
    ///
    /// The value has no JSON form, for example a map whose keys are no text.
    pub fn to_json(&self) -> Result<Value> {
        match &self.held {
            Held::Rust(value) => value.as_ref().json(),
            Held::Json(value) => Ok(Value::clone(value)),
            Held::Items(items) => items.iter().map(Self::to_json).collect(),
        }
    }
}

/// The value can be the words of a person or a secret, so only its type is shown.
impl fmt::Debug for DataValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DataValue({})", self.kind)
    }
}

/// Two values are equal when their types and their JSON are equal.
impl PartialEq for DataValue {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && match (self.to_json(), other.to_json()) {
                (Ok(own), Ok(other)) => own == other,
                _ => false,
            }
    }
}

#[derive(Serialize, Deserialize)]
struct Written {
    #[serde(rename = "type")]
    kind: DataType,
    value: Value,
}

impl Serialize for DataValue {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let written = Written {
            kind: self.kind.clone(),
            value: self.to_json().map_err(serde::ser::Error::custom)?,
        };
        written.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DataValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let written = Written::deserialize(deserializer)?;
        Ok(Self::typed_json(written.kind, written.value))
    }
}
