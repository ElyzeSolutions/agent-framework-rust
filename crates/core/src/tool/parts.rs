//! Finds the parts of a schema that hold for one value.

use std::ptr;

use serde_json::Value;

use super::schema::types_of;

fn list<'a>(schema: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    let items = schema.get(key).and_then(Value::as_array);
    items.into_iter().flatten()
}

/// The target of `$ref` inside of the schema.
fn target<'a>(schema: &Value, root: &'a Value) -> Option<&'a Value> {
    let path = schema.get("$ref")?.as_str()?;
    root.pointer(path.strip_prefix('#')?)
}

/// Adds the schemas that `more` names, and the ones that they name. Each schema is in the list one time, so a schema that points to
/// itself has an end.
fn collect<'a, I: Iterator<Item = &'a Value>>(
    schema: &'a Value,
    more: impl Fn(&'a Value) -> I,
) -> Vec<&'a Value> {
    let mut all = vec![schema];
    let mut position = 0;
    while let Some(schema) = all.get(position).copied() {
        position += 1;
        for part in more(schema) {
            if !all.iter().any(|known| ptr::eq(*known, part)) {
                all.push(part);
            }
        }
    }
    all
}

/// The schemas that hold at the same time: the schema, the target of its `$ref`, and `allOf`. A schema can say something beside its
/// `$ref`. For example, the name of a variant of an enum stands there.
pub(super) fn layers<'a>(schema: &'a Value, root: &'a Value) -> Vec<&'a Value> {
    collect(schema, |schema| {
        target(schema, root)
            .into_iter()
            .chain(list(schema, "allOf"))
    })
}

/// All types that a schema names for a value that is not an object and not a list. For such a value, a union is only a longer list of
/// types.
pub(super) fn all_types<'a>(schema: &'a Value, root: &'a Value) -> Vec<&'a str> {
    let all = collect(schema, |schema| {
        let parts = ["allOf", "anyOf", "oneOf"].map(|key| list(schema, key));
        target(schema, root)
            .into_iter()
            .chain(parts.into_iter().flatten())
    });
    all.into_iter().flat_map(types_of).collect()
}

/// The unions of these layers. A value fits one part of each of them.
pub(super) fn unions<'a>(layers: &[&'a Value]) -> impl Iterator<Item = &'a [Value]> {
    let all = layers.iter().flat_map(|layer| {
        let lists = ["anyOf", "oneOf"].map(|key| layer.get(key).and_then(Value::as_array));
        lists.into_iter().flatten()
    });
    all.map(Vec::as_slice)
}

/// True when a name fits a pattern. Rust types with whole numbers as keys give the two patterns here. Another pattern is not checked.
fn fits_pattern(name: &str, pattern: &str) -> bool {
    let digits = match pattern {
        r"^\d+$" => name,
        r"^-?\d+$" => name.strip_prefix('-').unwrap_or(name),
        _ => return true,
    };
    !digits.is_empty() && digits.bytes().all(|digit| digit.is_ascii_digit())
}

/// What one layer says about a field.
fn field_of<'a>(layer: &'a Value, name: &str) -> Option<&'a Value> {
    let known = layer.get("properties").and_then(|known| known.get(name));
    known.or_else(|| {
        let patterns = layer.get("patternProperties")?.as_object()?;
        let mut fitting = patterns
            .iter()
            .filter(|(pattern, _)| fits_pattern(name, pattern));
        fitting.next().map(|(_, schema)| schema)
    })
}

/// The schemas of a field, from all layers.
pub(super) fn field_schemas<'a>(
    layers: &[&'a Value],
    name: &str,
) -> impl Iterator<Item = &'a Value> {
    layers.iter().filter_map(move |layer| {
        let others = || layer.get("additionalProperties");
        field_of(layer, name).or_else(others)
    })
}

/// True when a layer names the field in `properties`.
pub(super) fn is_named(layers: &[&Value], name: &str) -> bool {
    let mut known = layers.iter().filter_map(|layer| layer.get("properties"));
    known.any(|known| known.get(name).is_some())
}

/// True when a layer takes no other names and no layer knows this one.
pub(super) fn is_unknown(layers: &[&Value], name: &str) -> bool {
    let is_closed = |layer: &&Value| layer.get("additionalProperties") == Some(&Value::Bool(false));
    layers.iter().any(is_closed) && layers.iter().all(|layer| field_of(layer, name).is_none())
}

/// The schemas of the item at this position of a list, from all layers.
pub(super) fn item_schemas<'a>(
    layers: &[&'a Value],
    position: usize,
) -> impl Iterator<Item = &'a Value> {
    layers.iter().filter_map(move |layer| {
        let first = list(layer, "prefixItems").nth(position);
        first.or_else(|| layer.get("items"))
    })
}
