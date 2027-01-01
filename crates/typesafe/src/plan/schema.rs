//! Reads the part of JSON Schema that fits into questions. Everything else is refused, so that no rule of a tool gets lost.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use super::{Unfit, describe_value};

/// Keys that say something to a reader, and nothing about the value.
pub(super) const NOTES: [&str; 10] = [
    "$comment",
    "$id",
    "$schema",
    "default",
    "deprecated",
    "description",
    "examples",
    "readOnly",
    "title",
    "writeOnly",
];

/// A definition can point to itself.
const DEEPEST: usize = 16;

/// The schema of an argument without references.
pub(super) struct Resolved {
    pub(super) schema: JsonMap,
    pub(super) is_nullable: bool,
}

/// Fails when the schema has a key that is in none of the lists.
pub(super) fn refuse_others(schema: &JsonMap, known: &[&[&str]], place: &str) -> Result<(), Unfit> {
    let others = other_keys(schema, known);
    if others.is_empty() {
        return Ok(());
    }
    Err(format!("unsupported {place} schema constraints: {others}").into())
}

fn other_keys(schema: &JsonMap, known: &[&[&str]]) -> String {
    let is_known = |key: &str| known.iter().any(|list| list.contains(&key));
    let others = schema.keys().filter(|key| !is_known(key));
    let mut others: Vec<_> = others.map(String::as_str).collect();
    others.sort_unstable();
    others.join(", ")
}

/// A rule beside `$ref` or `anyOf` holds too. Nobody can ask for both, so the tool does not fit.
fn refuse_siblings(schema: &JsonMap, key: &str) -> Result<(), Unfit> {
    let others = other_keys(schema, &[&NOTES, &[key]]);
    if others.is_empty() {
        return Ok(());
    }
    Err(format!("{key} sibling constraints are not supported: {others}").into())
}

/// Follows `$ref` and reads `anyOf` with `null`.
pub(super) fn resolve(schema: &JsonMap, root: &JsonMap) -> Result<Resolved, Unfit> {
    resolve_at(schema, root, 0)
}

fn resolve_at(schema: &JsonMap, root: &JsonMap, depth: usize) -> Result<Resolved, Unfit> {
    if depth > DEEPEST {
        return Err("the schema is nested too deeply".into());
    }
    let mut resolved = schema.clone();
    if resolved.contains_key("$ref") {
        refuse_siblings(&resolved, "$ref")?;
        let target = resolved.remove("$ref");
        let target = target.as_ref().and_then(Value::as_str);
        let name = target.and_then(|target| target.strip_prefix("#/$defs/"));
        let name = name.ok_or("only local $defs references are supported")?;
        let known = root.get("$defs").and_then(|known| known.get(name));
        let Some(Value::Object(known)) = known else {
            return Err(format!("unresolved schema reference '#/$defs/{name}'").into());
        };
        let mut known = known.clone();
        known.extend(resolved);
        resolved = known;
    }
    let mut is_nullable = false;
    if resolved.contains_key("anyOf") {
        refuse_siblings(&resolved, "anyOf")?;
        let Some(Value::Array(parts)) = resolved.remove("anyOf") else {
            return Err("anyOf must be an array".into());
        };
        let is_null = |part: &Value| part.get("type") == Some(&json!("null"));
        let part = match parts.as_slice() {
            [Value::Object(part), null] | [null, Value::Object(part)]
                if is_null(null) && part.get("type") != Some(&json!("null")) =>
            {
                part
            }
            _ => return Err("only a single schema combined with null is supported".into()),
        };
        let mut nested = resolve_at(part, root, depth + 1)?.schema;
        nested.extend(resolved);
        resolved = nested;
        is_nullable = true;
    }
    is_nullable |= take_null_type(&mut resolved);
    join_constants(&mut resolved);
    Ok(Resolved {
        schema: resolved,
        is_nullable,
    })
}

/// `schemars` writes an optional `bool` as `"type": ["boolean", "null"]`. An enum names `null` in its values, so it needs no help.
fn take_null_type(schema: &mut JsonMap) -> bool {
    if schema.contains_key("enum") || schema.contains_key("const") {
        return false;
    }
    let Some(Value::Array(types)) = schema.get("type") else {
        return false;
    };
    let null = json!("null");
    let only = match types.as_slice() {
        [one, other] if *other == null && *one != null => one.clone(),
        [one, other] if *one == null && *other != null => other.clone(),
        _ => return false,
    };
    schema.insert("type".to_owned(), only);
    true
}

/// `schemars` writes an enum whose variants have a description as `oneOf` with one constant for each. That is an enum too.
fn join_constants(schema: &mut JsonMap) {
    let known: &[&[&str]] = &[&NOTES, &["const", "type"]];
    let constant = |part: &Value| {
        let part = part.as_object()?;
        let value = part.get("const")?;
        let types = types(part.get("type"), "").ok()?;
        let is_right = types.is_empty() || types.iter().any(|name| fits(value, name));
        (is_right && other_keys(part, known).is_empty()).then(|| value.clone())
    };
    let parts = schema.get("oneOf").and_then(Value::as_array);
    let values: Option<Vec<_>> = parts.and_then(|parts| parts.iter().map(constant).collect());
    let has_others = !other_keys(schema, &[&NOTES, &["oneOf"]]).is_empty();
    if let Some(mut values) = values.filter(|_| !has_others) {
        // A value that fits two parts fits no `oneOf`.
        let all = values.clone();
        values.retain(|value| all.iter().filter(|other| is_same(value, other)).count() == 1);
        schema.remove("oneOf");
        schema.insert("enum".to_owned(), values.into());
    }
}

/// JSON Schema compares numbers by value: `1` and `1.0` are the same.
fn is_same(one: &Value, other: &Value) -> bool {
    one == other || one.is_number() && one.as_f64() == other.as_f64()
}

/// Fails when a value does not have the type beside it. A call with it would break the schema.
pub(super) fn check_types(values: &[Value], schema: &JsonMap, place: &str) -> Result<(), Unfit> {
    let names = types(schema.get("type"), place)?;
    let is_right = |value: &Value| names.is_empty() || names.iter().any(|name| fits(value, name));
    let Some(wrong) = values.iter().find(|value| !is_right(value)) else {
        return Ok(());
    };
    let declared = match names.as_slice() {
        [one] => json!(one),
        many => json!(many),
    };
    Err(format!(
        "{place} value {} does not match declared type {}",
        describe_value(wrong),
        describe_value(&declared)
    )
    .into())
}

/// The names in `type`.
pub(super) fn types(names: Option<&Value>, place: &str) -> Result<Vec<String>, Unfit> {
    let names = match names {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::String(name)) => return Ok(vec![name.clone()]),
        Some(Value::Array(names)) if !names.is_empty() => names,
        Some(_) => return Err(wrong_type(place)),
    };
    let names = names.iter().map(|name| name.as_str().map(str::to_owned));
    names
        .collect::<Option<_>>()
        .ok_or_else(|| wrong_type(place))
}

fn wrong_type(place: &str) -> Unfit {
    format!("{place} type must be a string or non-empty string array").into()
}

/// Whether a value has this type. An unknown type has no values.
pub(super) fn fits(value: &Value, name: &str) -> bool {
    match name {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => false,
    }
}
