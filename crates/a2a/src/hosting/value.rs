//! Plain values as parts, for a target that takes no chat messages, for example a workflow.

use std::collections::HashSet;

use a2a::{Message as WireMessage, Part, PartContent};
use agent_framework_core::types::Result;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::invalid;
use super::modes::{BYTES, JSON, Modes, TEXT};

/// How deep the alternatives of a schema may be.
const DEPTH: usize = 32;

/// The three forms that a value can have in a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ValueKind {
    /// A text.
    Text,
    /// Bytes.
    Bytes,
    /// Anything else, as JSON.
    Json,
}

impl ValueKind {
    /// The kinds of a Rust type. It has no kind when nothing is known about it, as for a [`Value`].
    ///
    /// ```
    /// use agent_framework_a2a::ValueKind;
    ///
    /// assert_eq!(ValueKind::of::<String>(), [ValueKind::Text]);
    /// assert_eq!(ValueKind::of::<Option<u32>>(), [ValueKind::Json]);
    /// ```
    #[must_use]
    pub fn of<T: JsonSchema>() -> Vec<Self> {
        Self::of_schema(schemars::schema_for!(T).as_value())
    }

    /// The kinds of a JSON schema. A string with the format `binary` stands for bytes.
    #[must_use]
    pub fn of_schema(schema: &Value) -> Vec<Self> {
        let mut found = HashSet::new();
        collect(schema, schema, DEPTH, &mut HashSet::new(), &mut found);
        let mut found: Vec<_> = found.into_iter().collect();
        found.sort_unstable();
        found
    }

    /// The name of the kind on a card.
    #[must_use]
    pub fn mode(self) -> &'static str {
        match self {
            Self::Text => TEXT,
            Self::Bytes => BYTES,
            Self::Json => JSON,
        }
    }
}

/// Follows each reference one time, so a type that has itself inside comes to an end.
fn collect<'a>(
    schema: &'a Value,
    root: &'a Value,
    depth: usize,
    followed: &mut HashSet<&'a str>,
    found: &mut HashSet<ValueKind>,
) {
    let Some(depth) = depth.checked_sub(1) else {
        return;
    };
    let target = schema.get("$ref").and_then(Value::as_str);
    let target = target.filter(|path| followed.insert(path));
    let target = target.and_then(|path| root.pointer(path.strip_prefix('#')?));
    if let Some(target) = target {
        collect(target, root, depth, followed, found);
    }
    for list in ["anyOf", "oneOf"] {
        let variants = schema.get(list).and_then(Value::as_array);
        for variant in variants.into_iter().flatten() {
            collect(variant, root, depth, followed, found);
        }
    }
    let types = match schema.get("type") {
        Some(Value::Array(types)) => types.as_slice(),
        Some(one) => std::slice::from_ref(one),
        None => &[],
    };
    let is_binary = schema.get("format").and_then(Value::as_str) == Some("binary");
    found.extend(types.iter().filter_map(|name| match name.as_str()? {
        "string" if is_binary => Some(ValueKind::Bytes),
        "string" => Some(ValueKind::Text),
        "array" | "boolean" | "integer" | "null" | "number" | "object" => Some(ValueKind::Json),
        _ => None,
    }));
}

/// A value of a part.
#[derive(Debug, Clone, PartialEq)]
pub enum A2AValue {
    /// A text.
    Text(String),
    /// Bytes.
    Bytes(Vec<u8>),
    /// JSON.
    Json(Value),
}

impl From<String> for A2AValue {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for A2AValue {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<Vec<u8>> for A2AValue {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Bytes(bytes)
    }
}

impl From<Value> for A2AValue {
    /// A JSON string is a text.
    fn from(value: Value) -> Self {
        match value {
            Value::String(text) => Self::Text(text),
            other => Self::Json(other),
        }
    }
}

impl A2AValue {
    /// The value as JSON. Bytes are a list of numbers.
    pub(super) fn into_json(self) -> Value {
        match self {
            Self::Text(text) => Value::String(text),
            Self::Bytes(bytes) => bytes.into(),
            Self::Json(value) => value,
        }
    }

    /// Reads the value as a type of the program.
    ///
    /// # Errors
    ///
    /// The value does not fit. The message names the field.
    pub fn parse<T: DeserializeOwned>(self) -> Result<T> {
        serde_path_to_error::deserialize(self.into_json()).map_err(|error| {
            invalid(format!("The A2A input is not valid: {error}")).with_source(error.into_inner())
        })
    }
}

/// Takes the only part of a message that has one of these kinds. Other parts are not looked at.
///
/// With modes, each part must also be of a type that the card names.
///
/// # Errors
///
/// No part fits, or more than one, or a part is not of one of the types of the card.
pub fn a2a_to_value(
    message: &WireMessage,
    kinds: &[ValueKind],
    input_modes: Option<&Modes>,
) -> Result<A2AValue> {
    if let Some(modes) = input_modes {
        modes.check_input(&message.parts)?;
    }
    let fitting = message.parts.iter().filter_map(|part| {
        let (kind, value) = match &part.content {
            PartContent::Text(text) => (ValueKind::Text, A2AValue::Text(text.clone())),
            PartContent::Raw(bytes) => (ValueKind::Bytes, A2AValue::Bytes(bytes.clone())),
            PartContent::Data(value) => (ValueKind::Json, A2AValue::Json(value.clone())),
            PartContent::Url(_) => return None,
        };
        kinds.contains(&kind).then_some(value)
    });
    let mut fitting: Vec<_> = fitting.collect();
    let found = fitting.len();
    if let (Some(value), 1) = (fitting.pop(), found) {
        return Ok(value);
    }
    let names: Vec<_> = kinds.iter().map(|kind| kind.mode()).collect();
    Err(invalid(format!(
        "A2A input must contain exactly one compatible part for modes [{}]; found {found}.",
        names.join(", ")
    )))
}

/// Reads the only fitting part of a message as a type of the program.
///
/// ```
/// use agent_framework_a2a::a2a_to_input;
/// use agent_framework_a2a::protocol::{Message, Part, Role};
///
/// #[derive(serde::Deserialize, schemars::JsonSchema)]
/// struct Order {
///     count: u32,
/// }
///
/// let part = Part::data(serde_json::json!({"count": 2}));
/// let order: Order = a2a_to_input(&Message::new(Role::User, vec![part]), None)?;
/// assert_eq!(order.count, 2);
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
///
/// # Errors
///
/// The same as [`a2a_to_value`]. Or the value does not fit the type, or nobody knows the form of the type.
pub fn a2a_to_input<T: DeserializeOwned + JsonSchema>(
    message: &WireMessage,
    input_modes: Option<&Modes>,
) -> Result<T> {
    let kinds = ValueKind::of::<T>();
    if kinds.is_empty() {
        let name = T::schema_name();
        return Err(invalid(format!(
            "Cannot convert A2A input for type '{name}'."
        )));
    }
    a2a_to_value(message, &kinds, input_modes)?.parse()
}

/// Makes one part of each value.
///
/// # Errors
///
/// A value has no form of one of the types of the card.
pub fn a2a_from_values<V: Into<A2AValue>>(
    values: impl IntoIterator<Item = V>,
    output_modes: Option<&Modes>,
) -> Result<Vec<Part>> {
    let values = values.into_iter().map(Into::into);
    values.map(|value| value.to_part(output_modes)).collect()
}
