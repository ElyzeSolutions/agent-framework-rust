//! Checks arguments against a schema that the program wrote.

use agent_framework_types::{JsonMap, Letters, spaced_json};
use serde_json::Value;

use super::schema::{has_type, is_one_of, narrow_number, type_name, types_of};
use super::{ArgumentError, ToolSpec};

impl ToolSpec {
    /// Checks the top level of the arguments against the schema: names that are required, names that the schema does not know,
    /// fixed values, and types. A whole number such as `3.0` becomes `3` when the schema wants an integer.
    ///
    /// It does not look into objects and lists, and it knows no other rule of JSON Schema. So it is not a border for security: the
    /// tool must check its input itself.
    ///
    /// # Errors
    ///
    /// The arguments do not fit.
    pub fn check(&self, mut arguments: JsonMap) -> Result<JsonMap, ArgumentError> {
        check_names(self, &arguments)?;
        let Some(properties) = self.parameters.get("properties") else {
            return Ok(arguments);
        };
        for (name, value) in &mut arguments {
            let Some(schema) = properties.get(name).filter(|schema| schema.is_object()) else {
                continue;
            };
            check_value(&self.name, name, value, schema)?;
            narrow_number(value, types_of(schema));
        }
        Ok(arguments)
    }
}

/// The names in `required` that are not there, in alphabetical order.
pub(super) fn missing_names<'a>(schema: &'a Value, arguments: &JsonMap) -> Vec<&'a str> {
    let required = schema.get("required").and_then(Value::as_array);
    let names = required.into_iter().flatten().filter_map(Value::as_str);
    let mut missing: Vec<_> = names
        .filter(|name| !arguments.contains_key(*name))
        .collect();
    missing.sort_unstable();
    missing
}

/// The names that a closed schema does not know, in alphabetical order.
fn unknown_names<'a>(schema: &Value, arguments: &'a JsonMap) -> Vec<&'a str> {
    if schema.get("additionalProperties") != Some(&Value::Bool(false)) {
        return Vec::new();
    }
    let properties = schema.get("properties").and_then(Value::as_object);
    let is_unknown = |name: &&str| properties.is_none_or(|known| !known.contains_key(*name));
    let names = arguments.keys().map(String::as_str);
    let mut unknown: Vec<_> = names.filter(is_unknown).collect();
    unknown.sort_unstable();
    unknown
}

fn check_names(spec: &ToolSpec, arguments: &JsonMap) -> Result<(), ArgumentError> {
    let tool = &spec.name;
    let missing = missing_names(&spec.parameters, arguments);
    if let Some(first) = missing.first() {
        let names = missing.join(", ");
        let detail = format!("Missing required argument(s) for '{tool}': {names}");
        return Err(ArgumentError::new(*first, "is required", detail));
    }
    let unknown = unknown_names(&spec.parameters, arguments);
    if !unknown.is_empty() {
        let names = unknown.join(", ");
        let detail = format!("Unexpected argument(s) for '{tool}': {names}");
        return Err(ArgumentError::new("*", "is not a known name", detail));
    }
    Ok(())
}

fn check_value(tool: &str, name: &str, value: &Value, schema: &Value) -> Result<(), ArgumentError> {
    let Some(problem) = problem_of(value, schema) else {
        return Ok(());
    };
    let is_list = schema.get("type").is_some_and(Value::is_array);
    let detail = match &problem {
        Problem::Value(allowed) => {
            let allowed = as_text(allowed);
            format!("Invalid value for '{name}' in '{tool}': value is not in {allowed}")
        }
        Problem::Type(types) => {
            let expected = match types.as_slice() {
                [one] if !is_list => (*one).to_owned(),
                many => format!("one of [{}]", many.join(", ")),
            };
            let found = type_name(value);
            format!("Invalid type for '{name}' in '{tool}': expected {expected}, got {found}")
        }
    };
    Err(ArgumentError::new(name, problem.rule(), detail))
}

fn as_text(allowed: &[Value]) -> String {
    spaced_json(&Value::from(allowed), Letters::Unicode, false)
}

/// Why one value does not fit.
pub(super) enum Problem<'a> {
    /// The value is not one of these.
    Value(&'a [Value]),
    /// The value has none of these types.
    Type(Vec<&'a str>),
}

impl<'a> Problem<'a> {
    /// The value must be one of these. An empty list allows each value.
    pub(super) fn of_value(value: &Value, allowed: &'a [Value]) -> Option<Self> {
        (!allowed.is_empty() && !is_one_of(value, allowed)).then_some(Self::Value(allowed))
    }

    /// The rule as the end of a sentence. It comes from the schema only.
    pub(super) fn rule(&self) -> String {
        match self {
            Self::Value(allowed) => format!("must be one of {}", as_text(allowed)),
            Self::Type(types) => format!("must be of type {}", types.join(" or ")),
        }
    }
}

/// Compares a value with `enum` and `type` of its schema, in this order.
pub(super) fn problem_of<'a>(value: &Value, schema: &'a Value) -> Option<Problem<'a>> {
    let listed = schema.get("enum").and_then(Value::as_array);
    let problem = listed.and_then(|allowed| Problem::of_value(value, allowed));
    if problem.is_some() {
        return problem;
    }
    let mut types = types_of(schema).peekable();
    types.peek()?;
    let has_no_type = !types.any(|name| has_type(value, name));
    has_no_type.then(|| Problem::Type(types_of(schema).collect()))
}
