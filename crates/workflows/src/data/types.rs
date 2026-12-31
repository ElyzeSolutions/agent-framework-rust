//! The types that come with the crate.

use std::collections::{BTreeMap, HashMap};

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, Message};
use serde_json::Value;

use super::{DataType, DataValue, WorkflowData};

macro_rules! named {
    ($($type:ty => $name:literal),* $(,)?) => {
        $(impl WorkflowData for $type {
            fn data_type() -> DataType {
                DataType::named($name)
            }
        })*
    };
}

named! {
    String => "string",
    bool => "boolean",
    i8 => "integer",
    i16 => "integer",
    i32 => "integer",
    i64 => "integer",
    isize => "integer",
    u8 => "integer",
    u16 => "integer",
    u32 => "integer",
    u64 => "integer",
    usize => "integer",
    f32 => "number",
    f64 => "number",
    Message => "message",
    Content => "content",
    AgentResponse => "agent_response",
    AgentResponseUpdate => "agent_response_update",
}

impl<T: WorkflowData> WorkflowData for Vec<T> {
    fn data_type() -> DataType {
        DataType::list(T::data_type())
    }

    fn from_value(value: &DataValue) -> Option<Self> {
        match value.items() {
            // Each collected message is still a Rust value, so nothing is lost on a way through JSON.
            Some(items) => items.iter().map(T::from_value).collect(),
            None => value.read(),
        }
    }
}

impl<T: WorkflowData> WorkflowData for BTreeMap<String, T> {
    fn data_type() -> DataType {
        DataType::Map(Box::new(T::data_type()))
    }
}

impl<T: WorkflowData, S> WorkflowData for HashMap<String, T, S>
where
    S: std::hash::BuildHasher + Default + Clone + Send + Sync + 'static,
{
    fn data_type() -> DataType {
        DataType::Map(Box::new(T::data_type()))
    }
}

impl<T: WorkflowData> WorkflowData for Option<T> {
    fn data_type() -> DataType {
        DataType::OneOf(vec![T::data_type(), DataType::named("null")])
    }
}

/// Plain JSON takes everything, and each handler that can read it takes it.
impl WorkflowData for Value {
    fn data_type() -> DataType {
        DataType::Any
    }

    fn from_value(value: &DataValue) -> Option<Self> {
        value.to_json().ok()
    }

    fn into_value(self) -> DataValue {
        DataValue::json(self)
    }
}

/// A handler for `DataValue` takes everything as it is. What it sends keeps its type.
impl WorkflowData for DataValue {
    fn data_type() -> DataType {
        DataType::Any
    }

    fn from_value(value: &DataValue) -> Option<Self> {
        Some(value.clone())
    }

    fn into_value(self) -> DataValue {
        self
    }
}
