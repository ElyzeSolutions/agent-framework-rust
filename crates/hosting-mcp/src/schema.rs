//! The name of a tool, and the check of arguments against its schema.

use std::fmt::Write as _;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use jsonschema::Validator;
use jsonschema::paths::{Location, LocationSegment};
use rmcp::model::ErrorData;
use serde_json::Value;

/// The compiled schema.
pub(crate) struct Schema(Validator);

impl Schema {
    pub(crate) fn new(schema: &JsonMap) -> Result<Self> {
        let schema = Value::Object(schema.clone());
        let made = jsonschema::validator_for(&schema).map_err(|error| {
            let place = path(error.instance_path());
            let text = format!("the schema of the tool has a mistake at {place}: {error}");
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        Ok(Self(made))
    }

    /// The error names the place and the rule, and not the value: a caller can log it.
    pub(crate) fn check(&self, arguments: &Value) -> Result<(), ErrorData> {
        let errors = self.0.iter_errors(arguments);
        // The mistake nearest to the root explains the most.
        let first = errors.min_by_key(|error| error.instance_path().segments().count());
        let Some(error) = first else { return Ok(()) };
        let place = path(error.instance_path());
        let rule = error.kind().keyword();
        let text = format!("Invalid MCP tool arguments at {place} (failed '{rule}').");
        Err(ErrorData::invalid_params(text, None))
    }
}

fn path(place: &Location) -> String {
    let mut text = String::from("$");
    for step in place.segments() {
        // A `String` takes each text.
        let _ = match step {
            LocationSegment::Property(name) => write!(text, ".{name}"),
            LocationSegment::Index(index) => write!(text, "[{index}]"),
        };
    }
    text
}

/// A name without the signs that the name of a tool must not have. Without any good sign it is `other`.
pub(crate) fn tool_name(from: &str, other: &str) -> String {
    let mut name = String::with_capacity(from.len());
    for sign in from.chars() {
        if sign.is_ascii_alphanumeric() || "_.-".contains(sign) {
            name.push(sign);
        } else if !name.ends_with('\0') {
            name.push('\0');
        }
    }
    let name = name.replace('\0', "_");
    let name = name.trim_matches('_');
    if name.is_empty() { other } else { name }.to_owned()
}
