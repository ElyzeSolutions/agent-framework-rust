//! Schemas that the service can follow exactly.
//!
//! It accepts them only in one form: each object says that it has no other fields and lists all its fields as required, a union is
//! `anyOf`, and a reference stands alone. A field that can be absent has `null` as one of its types.

use std::collections::HashSet;

use agent_framework_core::types::JsonMap;
use serde_json::Value;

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
pub(super) fn schema(root: &Value) -> Value {
    Strict {
        root,
        open: Vec::new(),
    }
    .copy(root)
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
}

impl Strict<'_> {
    fn copy(&mut self, schema: &Value) -> Value {
        let Value::Object(map) = schema else {
            return schema.clone();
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
            joined.remove("allOf");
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
                "$defs" | "definitions" | "properties" => (key.as_str(), self.fields(value)),
                "items" | "additionalProperties" => (key.as_str(), self.copy(value)),
                "anyOf" | "allOf" | "prefixItems" => (key.as_str(), self.list(value)),
                "oneOf" if !map.contains_key("anyOf") => ("anyOf", self.list(value)),
                _ => (key.as_str(), value.clone()),
            };
            out.insert(key.to_owned(), value);
        }
        if let Some(Value::Object(properties)) = out.get("properties") {
            let names: Vec<_> = properties.keys().cloned().collect();
            out.insert("required".to_owned(), names.into());
        }
        if is_object(&out) {
            out.entry("additionalProperties")
                .or_insert(Value::Bool(false));
        }
        out.into()
    }

    fn fields(&mut self, fields: &Value) -> Value {
        let Value::Object(map) = fields else {
            return fields.clone();
        };
        let copies = map.iter().map(|(key, it)| (key.clone(), self.copy(it)));
        Value::Object(copies.collect())
    }

    fn list(&mut self, list: &Value) -> Value {
        match list {
            Value::Array(items) => items.iter().map(|it| self.copy(it)).collect(),
            other => other.clone(),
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
    fn write_out(&mut self, place: &str, map: &JsonMap) -> Value {
        let is_known = self.open.iter().any(|open| open == place)
            || !self.open.is_empty() && self.is_recursive(place);
        let Some(Value::Object(found)) = self.find(place).filter(|_| !is_known) else {
            return JsonMap::from_iter([("$ref".to_owned(), place.into())]).into();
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
