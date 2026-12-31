//! Puts the parts of a schema into the places that name them. The screen of Microsoft does not follow a `$ref`.

use serde_json::{Map, Value};

use crate::json::Json as _;

/// So many names get their part. A schema that uses its parts again and again would become very large.
const MAX_PARTS: usize = 1000;

struct Flat<'a> {
    parts: &'a Map<String, Value>,
    /// The parts around the present place. A part inside itself keeps its `$ref`.
    around: Vec<&'a str>,
    left: usize,
    is_complete: bool,
}

/// The same schema without `$ref`, when that is possible.
pub(super) fn flat_schema(mut schema: Value) -> Value {
    let Some(fields) = schema.as_object_mut() else {
        return schema;
    };
    let Some(Value::Object(parts)) = fields.remove("$defs") else {
        return schema;
    };
    let mut flat = Flat {
        parts: &parts,
        around: Vec::new(),
        left: MAX_PARTS,
        is_complete: true,
    };
    let mut made = flat.value(&schema);
    if !flat.is_complete {
        made.set("$defs", parts.into());
    }
    made
}

impl<'a> Flat<'a> {
    fn value(&mut self, value: &'a Value) -> Value {
        match value {
            Value::Object(fields) => self.object(fields),
            Value::Array(items) => items.iter().map(|item| self.value(item)).collect(),
            other => other.clone(),
        }
    }

    fn object(&mut self, fields: &'a Map<String, Value>) -> Value {
        let parts = self.parts;
        let link = fields.get("$ref").and_then(Value::as_str);
        let name = link.and_then(|link| link.strip_prefix("#/$defs/"));
        let part = name.and_then(|name| parts.get_key_value(name));
        let part = part.filter(|(name, _)| self.left > 0 && !self.around.contains(&name.as_str()));
        let mut made = Map::new();
        if let Some((name, Value::Object(part))) = part {
            self.left -= 1;
            self.around.push(name);
            if let Value::Object(part) = self.object(part) {
                made = part;
            }
            self.around.pop();
        } else if let Some(link) = link {
            self.is_complete = false;
            made.insert("$ref".to_owned(), link.into());
        }
        // What stands beside the name, such as a description, counts more than the part.
        let beside = fields.iter().filter(|(name, _)| *name != "$ref");
        made.extend(beside.map(|(name, value)| (name.clone(), self.value(value))));
        Value::Object(made)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_part_comes_to_its_place() {
        let schema = json!({
            "type": "object",
            "properties": { "choice": { "$ref": "#/$defs/Choice", "description": "Own" } },
            "$defs": {
                "Choice": { "enum": ["a", "b"], "description": "Part", "items": { "$ref": "#/$defs/Word" } },
                "Word": { "type": "string" },
            },
        });
        let choice =
            json!({ "enum": ["a", "b"], "description": "Own", "items": { "type": "string" } });
        let expected = json!({ "type": "object", "properties": { "choice": choice } });
        assert_eq!(flat_schema(schema), expected);
    }

    #[test]
    fn a_part_inside_itself_keeps_its_name() {
        let tree = json!({ "properties": { "next": { "$ref": "#/$defs/Tree" } } });
        let schema = json!({ "$ref": "#/$defs/Tree", "$defs": { "Tree": tree } });
        let made = flat_schema(schema);
        assert_eq!(
            made["properties"]["next"],
            json!({ "$ref": "#/$defs/Tree" })
        );
        assert_eq!(made["$defs"]["Tree"], tree);
    }

    #[test]
    fn a_schema_does_not_grow_without_a_limit() {
        let mut parts = Map::new();
        for level in 0..60 {
            let next = json!({ "$ref": format!("#/$defs/L{}", level + 1) });
            parts.insert(format!("L{level}"), json!({ "a": next, "b": next }));
        }
        let made = flat_schema(json!({ "$ref": "#/$defs/L0", "$defs": parts }));
        assert!(made.to_string().len() < 100_000);
    }
}
