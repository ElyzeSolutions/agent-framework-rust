//! The schema of an answer in the form of the service: no object may allow other fields.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

use super::item::wrong;

const RULE: &str = "additionalProperties";

/// Closes each object that says nothing about other fields, and the root in each case.
///
/// # Errors
///
/// An object inside of the schema is open on purpose. The service refuses it, and to close it would change what the program asks for.
pub(super) fn closed(mut schema: Value) -> Result<Value> {
    if let Value::Object(root) = &mut schema {
        root.insert(RULE.to_owned(), false.into());
    }
    close(&mut schema, &mut Vec::new())?;
    Ok(schema)
}

/// `place` is the way from the root to this schema, for the text of an error.
fn close(schema: &mut Value, place: &mut Vec<String>) -> Result<()> {
    let Value::Object(fields) = schema else {
        return Ok(());
    };
    if is_object(fields) {
        let rule = fields.entry(RULE).or_insert(Value::Bool(false));
        if *rule != Value::Bool(false) {
            return Err(wrong(format!(
                "The schema of the answer has an open object at '{}': additionalProperties is not false. Anthropic takes only a \
                 schema without open objects. Name all fields, or use a list of names and values.",
                place.join(".")
            )));
        }
    }
    for (key, value) in fields.iter_mut() {
        place.push(key.clone());
        match (key.as_str(), value) {
            ("properties" | "$defs" | "definitions", Value::Object(all)) => {
                for (name, value) in all.iter_mut() {
                    place.push(name.clone());
                    close(value, place)?;
                    place.pop();
                }
            }
            ("anyOf" | "allOf" | "oneOf" | "prefixItems", Value::Array(all)) => {
                for (number, value) in all.iter_mut().enumerate() {
                    place.push(number.to_string());
                    close(value, place)?;
                    place.pop();
                }
            }
            ("items", value) => close(value, place)?,
            _ => {}
        }
        place.pop();
    }
    Ok(())
}

/// A field that can be absent has a list of types, for example `["object", "null"]`.
fn is_object(fields: &JsonMap) -> bool {
    match fields.get("type") {
        Some(Value::String(kind)) => kind == "object",
        Some(Value::Array(kinds)) => kinds.iter().any(|kind| kind == "object"),
        _ => false,
    }
}
