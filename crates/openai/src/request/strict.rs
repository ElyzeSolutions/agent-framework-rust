//! Schemas that the service can follow exactly.
//!
//! It accepts them only in one form: each object says that it has no other fields and lists all its fields as required, a union is
//! `anyOf`, and a reference stands alone. A field that can be absent has `null` as one of its types.

use std::collections::HashSet;

use agent_framework_core::types::{Error, JsonMap, Result};
use serde_json::Value;

use super::search::wrong;

/// The places to which a schema refers.
fn references<'a>(schema: &'a Value, out: &mut Vec<&'a str>) {
    match schema {
        Value::Object(map) => {
            out.extend(map.get("$ref").and_then(Value::as_str));
            // Definitions inside of a definition are found through the references to them.
            let fields = map
                .iter()
                .filter(|(key, _)| !matches!(key.as_str(), "$defs" | "definitions"));
            fields.for_each(|(_, value)| references(value, out));
        }
        Value::Array(items) => items.iter().for_each(|item| references(item, out)),
        _ => {}
    }
}

/// A copy of this schema in the form of the service.
///
/// # Errors
///
/// An object of the schema allows fields that it does not name. The service refuses it, and to close it would change what the
/// program asks for.
pub(super) fn schema(root: &Value) -> Result<Value> {
    Strict {
        root,
        open: Vec::new(),
        place: Vec::new(),
    }
    .copy(root)
}

/// Closes each object that says nothing about more fields. Everything else stays. The answer `false` means that an object is open on
/// purpose, so the service cannot follow the schema exactly.
pub(super) fn close(schema: &mut Value) -> bool {
    let Value::Object(map) = schema else {
        return true;
    };
    let mut is_closed = true;
    if is_object(map) && map.contains_key("type") {
        // The parts of an `allOf` have more fields together than each one names.
        let is_joined = map.contains_key("allOf");
        match map.get("additionalProperties") {
            None if is_joined => {}
            None => {
                map.insert("additionalProperties".to_owned(), Value::Bool(false));
            }
            Some(rule) => is_closed = *rule == Value::Bool(false),
        }
    }
    for (key, value) in map {
        match (key.as_str(), value) {
            ("properties" | "$defs" | "definitions", Value::Object(fields)) => {
                for field in fields.values_mut() {
                    is_closed &= close(field);
                }
            }
            ("anyOf" | "oneOf" | "prefixItems", Value::Array(items)) => {
                for item in items {
                    is_closed &= close(item);
                }
            }
            ("items", item) => is_closed &= close(item),
            _ => {}
        }
    }
    is_closed
}

/// The schema of the arguments of a function in the form that the service can follow exactly, for a function with `strict: true`.
///
/// `None` when this form would mean something else: an argument can be left out, an object is open, or the schema has a rule that the
/// service does not know.
#[must_use]
pub fn exact_arguments(root: &Value) -> Option<Value> {
    let is_empty = |map: &JsonMap| !map.contains_key("properties");
    let mut root = root.clone();
    if let Some(map) = root.as_object_mut().filter(|map| is_empty(map)) {
        map.insert("properties".to_owned(), JsonMap::new().into());
    }
    is_exact(&root).then(|| schema(&root).ok()).flatten()
}

/// The rules that keep their meaning in the form of the service.
const EXACT: [&str; 23] = [
    "$defs",
    "$ref",
    "$schema",
    "additionalProperties",
    "anyOf",
    "const",
    "default",
    "definitions",
    "description",
    "enum",
    "exclusiveMaximum",
    "exclusiveMinimum",
    "format",
    "items",
    "maxItems",
    "maximum",
    "minItems",
    "minimum",
    "multipleOf",
    "oneOf",
    "pattern",
    "title",
    "type",
];

fn is_exact(schema: &Value) -> bool {
    // `true` allows everything, and the service wants a type at each place.
    let Value::Object(map) = schema else {
        return false;
    };
    let is_typed = ["type", "anyOf", "oneOf", "$ref", "enum", "const"];
    if !is_typed.iter().any(|key| map.contains_key(*key))
        || is_object(map) && !map.contains_key("properties")
    {
        return false;
    }
    let required = map.get("required").and_then(Value::as_array);
    let is_required = |name: &String| required.is_some_and(|all| all.iter().any(|it| it == name));
    map.iter().all(|(key, value)| match (key.as_str(), value) {
        ("required", _) => true,
        ("default", value) => value.is_null(),
        ("properties", Value::Object(fields)) => {
            fields.keys().all(is_required) && fields.values().all(is_exact)
        }
        ("$defs" | "definitions", Value::Object(fields)) => fields.values().all(is_exact),
        ("anyOf" | "oneOf", Value::Array(items)) => items.iter().all(is_exact),
        ("items", item) => is_exact(item),
        (key, _) => EXACT.contains(&key),
    })
}

/// The name of a format with only the characters that the service accepts.
pub(super) fn name(name: &str) -> String {
    const LONGEST: usize = 64;
    let allowed = |char: char| char.is_ascii_alphanumeric() || matches!(char, '_' | '-');
    let chars = name.chars().take(LONGEST);
    chars
        .map(|char| if allowed(char) { char } else { '_' })
        .collect()
}

/// The formats of a text that the service knows.
const FORMATS: [&str; 9] = [
    "date-time",
    "time",
    "date",
    "duration",
    "email",
    "hostname",
    "ipv4",
    "ipv6",
    "uuid",
];

struct Strict<'a> {
    root: &'a Value,
    /// The references that are being written out. A type can contain itself.
    open: Vec<String>,
    /// Where the copy is, for the text of an error.
    place: Vec<String>,
}

impl Strict<'_> {
    /// The copy of a schema at this place inside of the one before.
    fn copy_at(&mut self, place: &str, schema: &Value) -> Result<Value> {
        self.place.push(place.to_owned());
        let copy = self.copy(schema);
        self.place.pop();
        copy
    }

    fn copy(&mut self, schema: &Value) -> Result<Value> {
        let Value::Object(map) = schema else {
            return Ok(schema.clone());
        };
        if let Some(Value::String(place)) = map.get("$ref")
            && map.len() > 1
        {
            return self.write_out(place, map);
        }
        if let Some([Value::Object(only)]) =
            map.get("allOf").and_then(Value::as_array).map(|all| &**all)
        {
            let mut joined = map.clone();
            joined.retain(|key, _| key != "allOf");
            joined.extend(only.clone());
            return self.copy(&joined.into());
        }
        let mut out = JsonMap::new();
        for (key, value) in map {
            let (key, value) = match key.as_str() {
                // The field can be null, so the default says nothing.
                "default" if value.is_null() => continue,
                // The service refuses the whole schema because of a name that it does not know, such as `uint32`.
                "format" if !value.as_str().is_some_and(|name| FORMATS.contains(&name)) => continue,
                "$defs" | "definitions" | "properties" => (key.as_str(), self.fields(key, value)?),
                "items" => (key.as_str(), self.copy_at(key, value)?),
                "anyOf" | "allOf" | "prefixItems" => (key.as_str(), self.list(key, value)?),
                "oneOf" if !map.contains_key("anyOf") => ("anyOf", self.list(key, value)?),
                _ => (key.as_str(), value.clone()),
            };
            out.insert(key.to_owned(), value);
        }
        if let Some(Value::Object(properties)) = out.get("properties") {
            let names: Vec<_> = properties.keys().cloned().collect();
            out.insert("required".to_owned(), names.into());
        }
        if is_object(&out) {
            let rule = out
                .entry("additionalProperties")
                .or_insert(Value::Bool(false));
            if *rule != Value::Bool(false) {
                return Err(self.open_object());
            }
        }
        Ok(out.into())
    }

    fn open_object(&self) -> Error {
        let place = if self.place.is_empty() {
            "its root".to_owned()
        } else {
            format!("'{}'", self.place.join("."))
        };
        wrong(format!(
            "The schema of the answer has an open object at {place}: additionalProperties is not false. The service follows only a \
             schema without open objects exactly. Name all fields, or set strict to false."
        ))
    }

    fn fields(&mut self, name: &str, fields: &Value) -> Result<Value> {
        let Value::Object(map) = fields else {
            return Ok(fields.clone());
        };
        self.place.push(name.to_owned());
        let copies = map
            .iter()
            .map(|(key, it)| Ok((key.clone(), self.copy_at(key, it)?)));
        let copies = copies.collect::<Result<_>>();
        self.place.pop();
        Ok(Value::Object(copies?))
    }

    fn list(&mut self, name: &str, list: &Value) -> Result<Value> {
        match list {
            Value::Array(items) => items.iter().map(|it| self.copy_at(name, it)).collect(),
            other => Ok(other.clone()),
        }
    }

    fn find(&self, place: &str) -> Option<&Value> {
        self.root.pointer(place.strip_prefix('#')?)
    }

    /// True for a definition that contains itself, also through others.
    fn is_recursive(&self, place: &str) -> bool {
        let mut seen = HashSet::new();
        let mut next = vec![place];
        while let Some(from) = next.pop() {
            let mut found = Vec::new();
            if let Some(schema) = self.find(from) {
                references(schema, &mut found);
            }
            if found.contains(&place) {
                return true;
            }
            next.extend(found.into_iter().filter(|it| seen.insert(*it)));
        }
        false
    }

    /// A reference with more fields beside it: the definition itself, and these fields win.
    ///
    /// Inside of another definition that is written out, only the reference to a recursive one stays. Else a few types that contain each
    /// other would give megabytes.
    fn write_out(&mut self, place: &str, map: &JsonMap) -> Result<Value> {
        let is_known = self.open.iter().any(|open| open == place)
            || !self.open.is_empty() && self.is_recursive(place);
        let Some(Value::Object(found)) = self.find(place).filter(|_| !is_known) else {
            return Ok(JsonMap::from_iter([("$ref".to_owned(), place.into())]).into());
        };
        let mut joined = found.clone();
        let own = map.iter().filter(|(key, _)| *key != "$ref");
        joined.extend(own.map(|(key, value)| (key.clone(), value.clone())));
        self.open.push(place.to_owned());
        let out = self.copy(&joined.into());
        self.open.pop();
        out
    }
}

fn is_object(schema: &JsonMap) -> bool {
    let named = match schema.get("type") {
        Some(Value::String(name)) => name == "object",
        Some(Value::Array(names)) => names.iter().any(|name| name == "object"),
        _ => false,
    };
    named || schema.contains_key("properties")
}
