//! Fits arguments of a model to a Rust type.
//!
//! Models write `"3"` or `3.0` for a whole number. serde refuses both, so this step comes before it. It changes a value only when the
//! schema names its type, and never when the value has an allowed type already.

use agent_framework_types::JsonMap;
use serde_json::Value;

use super::arguments::{Problem, missing_names, problem_of};
use super::parts::{all_types, field_schemas, is_unknown, item_schemas, layers, unions};
use super::schema::{has_type, narrow_number, read_integer};

/// The most steps into a schema. No JSON text that serde reads is deeper.
pub(super) const MAX_DEPTH: usize = 256;

/// Compares a value with `const`, `enum` and `type` of one schema.
pub(super) fn problem_at<'a>(value: &Value, schema: &'a Value) -> Option<Problem<'a>> {
    let fixed = schema.get("const").map(std::slice::from_ref);
    let fixed = fixed.and_then(|fixed| Problem::of_value(value, fixed));
    fixed.or_else(|| problem_of(value, schema))
}

/// How well a value must fit a part of a union.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// Each field has an allowed type.
    Exact,
    /// Each field has an allowed type after its conversion.
    Converted,
    /// The names are right, and so are the fixed values.
    Names,
}

/// Works with one schema.
#[derive(Clone, Copy)]
pub(super) struct Converter<'a> {
    /// The whole schema, for `$ref`.
    pub(super) root: &'a Value,
    /// Also reads numbers and `true` from a text. Without it, only `3.0` becomes `3`.
    pub(super) reads_text: bool,
}

const fn is_container(value: &Value) -> bool {
    matches!(value, Value::Object(_) | Value::Array(_))
}

impl<'a> Converter<'a> {
    /// Changes texts and numbers into the types that the schema wants, at each depth.
    pub(super) fn convert(self, value: &mut Value) {
        self.convert_part(value, self.root, 0);
    }

    fn convert_part(self, value: &mut Value, schema: &'a Value, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        if !is_container(value) {
            self.convert_scalar(value, &all_types(schema, self.root));
            return;
        }
        let layers = layers(schema, self.root);
        for union in unions(&layers) {
            if let Some(branch) = self.choose(value, union) {
                self.convert_part(value, branch, depth + 1);
            }
        }
        match value {
            Value::Object(fields) => {
                for (name, field) in fields {
                    for schema in field_schemas(&layers, name) {
                        self.convert_part(field, schema, depth + 1);
                    }
                }
            }
            Value::Array(items) => {
                for (position, item) in items.iter_mut().enumerate() {
                    for schema in item_schemas(&layers, position) {
                        self.convert_part(item, schema, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    fn convert_scalar(self, value: &mut Value, types: &[&str]) {
        narrow_number(value, types.iter().copied());
        let Value::String(text) = &*value else {
            return;
        };
        if !self.reads_text || types.iter().any(|name| has_type(value, name)) {
            return;
        }
        if let Some(converted) = types.iter().find_map(|name| read_text(text.trim(), name)) {
            *value = converted;
        }
    }

    /// The part of a union for this value. An exact fit comes first, so a text stays a text when one part wants a text.
    pub(super) fn choose(self, value: &Value, union: &'a [Value]) -> Option<&'a Value> {
        let all = [Fit::Exact, Fit::Converted, Fit::Names];
        all.into_iter()
            .find_map(|fit| union.iter().find(|branch| self.fits(value, branch, fit)))
    }

    /// Only the value and its fields or items count, not what is in them. So the work does not grow with the depth of a union in a
    /// union.
    fn fits(self, value: &Value, branch: &'a Value, fit: Fit) -> bool {
        if !is_container(value) {
            return self.takes(value, branch, fit);
        }
        let layers = layers(branch, self.root);
        if layers
            .iter()
            .any(|layer| problem_at(value, layer).is_some())
        {
            return false;
        }
        match value {
            Value::Object(fields) => {
                let is_complete = |layer: &&Value| missing_names(layer, fields).is_empty();
                layers.iter().all(is_complete)
                    && fields.iter().all(|(name, field)| {
                        !is_unknown(&layers, name)
                            && field_schemas(&layers, name)
                                .all(|schema| self.takes(field, schema, fit))
                    })
            }
            Value::Array(items) => items.iter().enumerate().all(|(position, item)| {
                item_schemas(&layers, position).all(|schema| self.takes(item, schema, fit))
            }),
            _ => true,
        }
    }

    /// True when the schema takes a value, without a look into the value.
    fn takes(self, value: &Value, schema: &'a Value, fit: Fit) -> bool {
        let layers = layers(schema, self.root);
        let is_right = |value: &Value| {
            layers
                .iter()
                .all(|layer| problem_at(value, layer).is_none())
        };
        if fit == Fit::Names {
            let is_fixed =
                |layer: &&&Value| layer.get("const").or_else(|| layer.get("enum")).is_some();
            let mut fixed = layers.iter().filter(is_fixed);
            return fixed.all(|layer| problem_at(value, layer).is_none());
        }
        if is_container(value) {
            return is_right(value);
        }
        let types = all_types(schema, self.root);
        let mut value = value.clone();
        if fit == Fit::Converted {
            self.convert_scalar(&mut value, &types);
        }
        is_right(&value) && (types.is_empty() || types.iter().any(|name| has_type(&value, name)))
    }
}

/// Reads a text as a value of this type.
fn read_text(text: &str, type_name: &str) -> Option<Value> {
    match type_name {
        "integer" => {
            let whole = text.split_once('.').filter(|(_, fraction)| {
                !fraction.is_empty() && fraction.bytes().all(|digit| digit == b'0')
            });
            read_integer(whole.map_or(text, |(whole, _)| whole))
        }
        // A whole number stays one, so no digit is lost.
        "number" => read_integer(text).or_else(|| {
            let float = text.parse().ok()?;
            serde_json::Number::from_f64(float).map(Value::Number)
        }),
        "boolean" if text.eq_ignore_ascii_case("true") => Some(Value::Bool(true)),
        "boolean" if text.eq_ignore_ascii_case("false") => Some(Value::Bool(false)),
        _ => None,
    }
}

/// The names that are not there, from all layers.
pub(super) fn first_missing<'a>(layers: &[&'a Value], fields: &JsonMap) -> Option<&'a str> {
    let missing = layers.iter().flat_map(|layer| missing_names(layer, fields));
    missing.min()
}
