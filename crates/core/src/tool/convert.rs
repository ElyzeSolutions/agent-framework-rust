//! Fits arguments of a model to a Rust type, and explains why they do not fit.
//!
//! Models write `"3"` or `3.0` for a whole number. serde refuses both, so this step comes before it. It changes a value only when the
//! schema names its type, and never when the value has an allowed type already.

use agent_framework_types::JsonMap;
use serde_json::Value;

use super::arguments::{missing_names, problem_of, unknown_names};
use super::schema::{has_type, narrow_number, read_integer, types_of};

/// The most references that point to each other. A schema can point to itself.
const MAX_HOPS: usize = 16;
/// The most steps into a schema. No JSON text that serde reads is deeper.
const MAX_DEPTH: usize = 256;

/// Follows `$ref` inside of the schema.
fn resolve<'a>(mut schema: &'a Value, root: &'a Value) -> &'a Value {
    for _ in 0..MAX_HOPS {
        let target = schema.get("$ref").and_then(Value::as_str);
        let Some(found) = target.and_then(|path| root.pointer(path.strip_prefix('#')?)) else {
            break;
        };
        schema = found;
    }
    schema
}

/// The parts of a union: `anyOf` or `oneOf`.
fn branches<'a>(schema: &'a Value, root: &'a Value) -> impl Iterator<Item = &'a Value> + Clone {
    let list = |key| schema.get(key).and_then(Value::as_array);
    let both = [list("anyOf"), list("oneOf")];
    let all = both.into_iter().flatten().flatten();
    all.map(move |branch| resolve(branch, root))
}

/// The part of a union for this value. Only the names and the types at the top of the value count, so the work does not grow with
/// the depth of a union in a union.
fn choose<'a>(value: &Value, schema: &'a Value, root: &'a Value) -> Option<&'a Value> {
    let fits = |branch: &&Value, is_strict: bool| {
        let Value::Object(fields) = value else {
            return problem_of(value, branch).is_none();
        };
        problem_of(value, branch).is_none()
            && missing_names(branch, fields).is_empty()
            && unknown_names(branch, fields).is_empty()
            && fields.iter().all(|(name, field)| {
                let Some(schema) = branch.get("properties").and_then(|all| all.get(name)) else {
                    return true;
                };
                let schema = resolve(schema, root);
                let is_fixed = schema.get("const").or_else(|| schema.get("enum")).is_some();
                !(is_strict || is_fixed) || problem_of(field, schema).is_none()
            })
    };
    let mut all = branches(schema, root);
    let strict = all.clone().find(|branch| fits(branch, true));
    strict.or_else(|| all.find(|branch| fits(branch, false)))
}

/// The schemas of the items of a list, one for each item. It ends when the schema says nothing about more items.
fn item_schemas(schema: &Value) -> impl Iterator<Item = &Value> {
    let first = schema.get("prefixItems").and_then(Value::as_array);
    let others = schema.get("items").into_iter().cycle();
    first.into_iter().flatten().chain(others)
}

/// Changes texts and numbers into the types that the schema wants, at each depth.
pub(super) fn convert(value: &mut Value, schema: &Value) {
    convert_part(value, schema, schema, 0);
}

fn convert_part(value: &mut Value, schema: &Value, root: &Value, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let schema = resolve(schema, root);
    if !value.is_object() && !value.is_array() {
        // For one value, a union is only a longer list of types.
        let types = types_of(schema).chain(branches(schema, root).flat_map(types_of));
        convert_scalar(value, &types);
        return;
    }
    if let Some(branch) = choose(value, schema, root) {
        convert_part(value, branch, root, depth + 1);
    }
    for part in schema
        .get("allOf")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        convert_part(value, part, root, depth + 1);
    }
    match value {
        Value::Object(fields) => {
            let known = schema.get("properties");
            let others = schema.get("additionalProperties");
            for (name, field) in fields {
                if let Some(schema) = known.and_then(|known| known.get(name)).or(others) {
                    convert_part(field, schema, root, depth + 1);
                }
            }
        }
        Value::Array(items) => {
            for (item, schema) in items.iter_mut().zip(item_schemas(schema)) {
                convert_part(item, schema, root, depth + 1);
            }
        }
        _ => {}
    }
}

fn convert_scalar<'a>(value: &mut Value, types: &(impl Iterator<Item = &'a str> + Clone)) {
    narrow_number(value, types.clone());
    let Value::String(text) = &*value else {
        return;
    };
    if types.clone().any(|name| has_type(value, name)) {
        return;
    }
    let text = text.trim();
    let converted = types.clone().find_map(|name| match name {
        "integer" => {
            let whole = text.split_once('.').filter(|(_, fraction)| {
                !fraction.is_empty() && fraction.bytes().all(|digit| digit == b'0')
            });
            read_integer(whole.map_or(text, |(whole, _)| whole))
        }
        "number" => read_number(text),
        "boolean" if text.eq_ignore_ascii_case("true") => Some(Value::Bool(true)),
        "boolean" if text.eq_ignore_ascii_case("false") => Some(Value::Bool(false)),
        _ => None,
    });
    if let Some(converted) = converted {
        *value = converted;
    }
}

/// Reads a number. A whole number stays one, so no digit is lost.
fn read_number(text: &str) -> Option<Value> {
    let float = || serde_json::Number::from_f64(text.parse().ok()?).map(Value::Number);
    read_integer(text).or_else(float)
}

/// The place and the rule of the first value that does not fit. The names and the rules come from the schema, so no text of the model
/// is in them.
pub(super) fn find_problem(value: &Value, schema: &Value) -> Option<(String, String)> {
    Search { root: schema }.find(value, schema, "", 0)
}

/// A number outside of its limits, for example 300 for a `u8`.
fn range_problem(value: &Value, schema: &Value) -> Option<String> {
    let number = value.as_f64()?;
    let limit = |name: &str| {
        let limit = schema.get(name)?;
        limit.as_f64().map(|float| (float, limit))
    };
    let low = limit("minimum").filter(|(low, _)| number < *low);
    let high = limit("maximum").filter(|(high, _)| number > *high);
    let low = low.map(|(_, limit)| format!("must be at least {limit}"));
    low.or_else(|| high.map(|(_, limit)| format!("must be at most {limit}")))
}

struct Search<'a> {
    root: &'a Value,
}

impl Search<'_> {
    fn find(
        &self,
        value: &Value,
        schema: &Value,
        path: &str,
        depth: usize,
    ) -> Option<(String, String)> {
        if depth > MAX_DEPTH {
            return None;
        }
        let schema = resolve(schema, self.root);
        let found =
            |rule: String| Some((if path.is_empty() { "*" } else { path }.to_owned(), rule));
        if let Some(problem) = problem_of(value, schema) {
            return found(problem.rule());
        }
        if let Some(rule) = range_problem(value, schema) {
            return found(rule);
        }
        let branch = choose(value, schema, self.root).or_else(|| self.only_branch(value, schema));
        if branch.is_none() && branches(schema, self.root).next().is_some() {
            return found("has none of the allowed forms".to_owned());
        }
        let all = schema.get("allOf").and_then(Value::as_array);
        let mut parts = branch.into_iter().chain(all.into_iter().flatten());
        parts
            .find_map(|part| self.find(value, part, path, depth + 1))
            .or_else(|| match value {
                Value::Object(fields) => self.find_field(fields, schema, path, depth),
                Value::Array(items) => {
                    let mut schemas = item_schemas(schema);
                    items.iter().enumerate().find_map(|(position, item)| {
                        let path = format!("{path}[{position}]");
                        self.find(item, schemas.next()?, &path, depth + 1)
                    })
                }
                _ => None,
            })
    }

    /// The one part of a union that has the type of the value, for example the object of an `Option`. It can say more than the union.
    fn only_branch<'s>(&'s self, value: &Value, schema: &'s Value) -> Option<&'s Value> {
        let mut fitting =
            branches(schema, self.root).filter(|branch| problem_of(value, branch).is_none());
        fitting.next().filter(|_| fitting.next().is_none())
    }

    fn find_field(
        &self,
        fields: &JsonMap,
        schema: &Value,
        path: &str,
        depth: usize,
    ) -> Option<(String, String)> {
        let place = |name: &str| match path {
            "" => name.to_owned(),
            path => format!("{path}.{name}"),
        };
        if let Some(name) = missing_names(schema, fields).first() {
            return Some((place(name), "is required".to_owned()));
        }
        if !unknown_names(schema, fields).is_empty() {
            return Some((place("*"), "is not a known name".to_owned()));
        }
        fields.iter().find_map(|(name, field)| {
            let known = schema.get("properties").and_then(|known| known.get(name));
            let name = if known.is_some() { name } else { "*" };
            let schema = known.or_else(|| schema.get("additionalProperties"))?;
            self.find(field, schema, &place(name), depth + 1)
        })
    }
}
