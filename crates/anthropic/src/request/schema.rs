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
/// Or the root names another schema in a way that cannot be closed.
pub(super) fn closed(mut schema: Value) -> Result<Value> {
    if let Value::Object(root) = &mut schema {
        take_reference(root)?;
        root.insert(RULE.to_owned(), false.into());
    }
    close(&mut schema, &mut Vec::new())?;
    Ok(schema)
}

/// Puts the definition that the root names into the root. The rule for other fields sees only the fields beside it, so next to a
/// reference it would forbid each field of the definition.
fn take_reference(root: &mut JsonMap) -> Result<()> {
    let mut names = Vec::new();
    while let Some(reference) = root.remove("$ref") {
        let name = reference.as_str().unwrap_or_default().to_owned();
        let found = name.strip_prefix('#').and_then(|place| {
            let (kind, name) = place.strip_prefix('/')?.split_once('/')?;
            let name = name.replace("~1", "/").replace("~0", "~");
            root.get(kind)?.get(&name)?.as_object().cloned()
        });
        let fits = |target: &JsonMap| {
            let is_note =
                |key: &str| ["title", "description", "$defs", "definitions"].contains(&key);
            let mut others = root.iter().filter(|(key, _)| !is_note(key));
            others.all(|(key, value)| target.get(key) == Some(value))
        };
        let Some(target) = found.filter(|target| !names.contains(&name) && fits(target)) else {
            return Err(wrong(format!(
                "The schema of the answer has the reference '{name}' at its root. Anthropic wants a closed object there: write its \
                 fields at the root."
            )));
        };
        names.push(name);
        for (key, value) in target {
            root.entry(key).or_insert(value);
        }
    }
    Ok(())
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
