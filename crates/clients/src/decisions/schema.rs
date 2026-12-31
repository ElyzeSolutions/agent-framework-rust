//! Reads the fields of a Rust type from its JSON schema.

use agent_framework_core::decision::DecisionItem;
use agent_framework_core::schema_of;
use agent_framework_core::types::{Error, ErrorKind, Result};
use schemars::JsonSchema;
use serde_json::Value;

/// The candidates of an enum: each variant with its name in JSON, and its comment as the description. Without a comment, the name is
/// the description too.
///
/// ```
/// use agent_framework_clients::candidates_of;
/// use agent_framework_core::decision::DecisionQuestion;
///
/// #[derive(serde::Deserialize, schemars::JsonSchema)]
/// enum Team {
///     /// Payments and invoices.
///     Billing,
///     /// Defects and errors.
///     Technical,
/// }
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// let team = DecisionQuestion::choice("team", candidates_of::<Team>()?);
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// The type is no enum with a text for each variant.
pub fn candidates_of<T: JsonSchema>() -> Result<Vec<DecisionItem>> {
    let schema = schema_of::<T>();
    TypeSchema(&schema).candidates(&schema, "the type")
}

pub(super) fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// The whole schema of a type, with its definitions.
#[derive(Clone, Copy)]
pub(super) struct TypeSchema<'a>(pub(super) &'a Value);

impl<'a> TypeSchema<'a> {
    /// The schema of a field, as it stands in the struct.
    pub(super) fn field(self, name: &str) -> Option<&'a Value> {
        self.0.get("properties")?.get(name)
    }

    /// The fields that JSON must have.
    pub(super) fn required(self) -> impl Iterator<Item = &'a str> {
        let names = self.0.get("required").and_then(Value::as_array);
        names.into_iter().flatten().filter_map(Value::as_str)
    }

    /// Follows a reference to the definitions.
    fn resolve(self, schema: &'a Value) -> &'a Value {
        let target = schema.get("$ref").and_then(Value::as_str);
        let target = target.and_then(|path| self.0.pointer(path.strip_prefix('#')?));
        target.unwrap_or(schema)
    }

    /// The comment of the field, or else the one of its type.
    pub(super) fn description(self, field: &'a Value) -> Option<&'a str> {
        let own = |schema: &'a Value| schema.get("description").and_then(Value::as_str);
        own(field).or_else(|| own(self.resolve(field)))
    }

    pub(super) fn is_number(self, field: &'a Value) -> bool {
        let kind = self.resolve(field).get("type");
        let names = kind.and_then(Value::as_array).into_iter().flatten();
        kind.into_iter().chain(names).any(|name| name == "number")
    }

    /// The values of an enum. `place` names the enum in an error.
    pub(super) fn candidates(self, schema: &'a Value, place: &str) -> Result<Vec<DecisionItem>> {
        let mut candidates = Vec::new();
        self.collect(schema, place, &mut candidates)?;
        if candidates.is_empty() {
            return Err(wrong(format!("{place} has no list of allowed texts.")));
        }
        Ok(candidates)
    }

    fn collect(self, schema: &'a Value, place: &str, found: &mut Vec<DecisionItem>) -> Result<()> {
        let schema = self.resolve(schema);
        let mut add = |value: &'a Value, description: Option<&'a str>| match value {
            Value::String(id) => {
                found.push(DecisionItem::new(id, description.unwrap_or(id)));
                Ok(())
            }
            // An optional field has this value too.
            Value::Null => Ok(()),
            _ => Err(wrong(format!("{place} allows a value that is no text."))),
        };
        if let Some(value) = schema.get("const") {
            let description = schema.get("description").and_then(Value::as_str);
            return add(value, description);
        }
        if let Some(values) = schema.get("enum").and_then(Value::as_array) {
            return values.iter().try_for_each(|value| add(value, None));
        }
        let parts = schema.get("oneOf").or_else(|| schema.get("anyOf"));
        if let Some(parts) = parts.and_then(Value::as_array) {
            let mut parts = parts.iter();
            return parts.try_for_each(|part| self.collect(part, place, found));
        }
        if schema.get("type").is_some_and(|name| name == "null") {
            return Ok(());
        }
        Err(wrong(format!("{place} is no enum with only texts.")))
    }
}
