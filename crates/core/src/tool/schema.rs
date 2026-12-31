//! JSON schemas of arguments.

use agent_framework_types::JsonMap;
use serde_json::Value;

/// Sorts the keys of a schema at each depth. The order of lists stays. So each process sends the same bytes, and the prompt cache of
/// the service works.
#[must_use]
pub fn canonical_schema(schema: Value) -> Value {
    match schema {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let sorted = entries
                .into_iter()
                .map(|(key, value)| (key, canonical_schema(value)));
            Value::Object(sorted.collect::<JsonMap>())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(canonical_schema).collect()),
        other => other,
    }
}

/// True when [`canonical_schema`] would change nothing.
pub(super) fn is_canonical(schema: &Value) -> bool {
    match schema {
        Value::Object(map) => map.keys().is_sorted() && map.values().all(is_canonical),
        Value::Array(items) => items.iter().all(is_canonical),
        _ => true,
    }
}

/// The schema of a Rust type.
///
/// Formats such as `int64` and `double` are left out: JSON Schema does not have them, and some services refuse them.
#[cfg(feature = "schema")]
#[must_use]
pub fn schema_of<T: schemars::JsonSchema>() -> Value {
    let settings = schemars::generate::SchemaSettings::draft2020_12()
        .with_transform(schemars::transform::RecursiveTransform(drop_number_format));
    let settings = settings.with_transform(schemars::transform::RecursiveTransform(open_any_value));
    let mut schema = settings.into_generator().into_root_schema_for::<T>();
    schema.remove("$schema");
    // Some services refuse an object without this key, and a struct without fields has none.
    if types_of(schema.as_value()).any(|name| name == "object") {
        let fields = schema.ensure_object();
        fields
            .entry("properties")
            .or_insert_with(|| JsonMap::new().into());
    }
    canonical_schema(schema.into())
}

#[cfg(feature = "schema")]
fn drop_number_format(schema: &mut schemars::Schema) {
    let is_number = types_of(schema.as_value()).any(|name| matches!(name, "integer" | "number"));
    if is_number {
        schema.remove("format");
    }
}

/// The schema of any value is `true` in a list and in a field. Python writes `{}`, and some services refuse `true`.
#[cfg(feature = "schema")]
fn open_any_value(schema: &mut schemars::Schema) {
    let open = |schema: &mut Value| {
        if *schema == Value::Bool(true) {
            *schema = JsonMap::new().into();
        }
    };
    if let Some(fields) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        fields.values_mut().for_each(open);
    }
    if let Some(items) = schema.get_mut("items") {
        open(items);
    }
}

/// The names in `type`: one name, a list, or nothing.
pub(super) fn types_of(schema: &Value) -> impl Iterator<Item = &str> + Clone {
    let types = schema.get("type");
    let many = types.and_then(Value::as_array).into_iter().flatten();
    types.into_iter().chain(many).filter_map(Value::as_str)
}

/// True when the value has this type. Each value has a type with an unknown name.
pub(super) fn has_type(value: &Value, name: &str) -> bool {
    match name {
        "string" => value.is_string(),
        // JSON has one type for numbers, so a model can write `3.0` for a whole number.
        "integer" => {
            value.is_i64()
                || value.is_u64()
                || value.as_f64().is_some_and(|float| float.fract() == 0.0)
        }
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => true,
    }
}

/// The name that JSON Schema has for the type of a value.
pub(super) fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_f64() => "number",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Turns `3.0` into `3` when the schema wants a whole number and allows no other number.
pub(super) fn narrow_number<'a>(
    value: &mut Value,
    mut types: impl Iterator<Item = &'a str> + Clone,
) {
    let wants_integer = types.clone().any(|name| name == "integer");
    if !wants_integer || types.any(|name| name == "number") {
        return;
    }
    let whole = value
        .as_f64()
        .filter(|float| value.is_f64() && float.fract() == 0.0);
    if let Some(integer) = whole.and_then(|float| read_integer(&format!("{float:.0}"))) {
        *value = integer;
    }
}

/// Reads a whole number that fits into 64 bits.
pub(super) fn read_integer(text: &str) -> Option<Value> {
    let signed = text.parse::<i64>().map(Value::from);
    signed
        .or_else(|_| text.parse::<u64>().map(Value::from))
        .ok()
}

/// True when `allowed` has the value. `3` and `3.0` are the same number here.
pub(super) fn is_one_of(value: &Value, allowed: &[Value]) -> bool {
    let is_same_number = |other: &Value| {
        let is_mixed = value.is_f64() != other.is_f64();
        is_mixed && value.is_number() && value.as_f64() == other.as_f64()
    };
    allowed
        .iter()
        .any(|other| other == value || is_same_number(other))
}
