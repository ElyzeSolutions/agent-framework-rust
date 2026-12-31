//! Explains why arguments do not fit a schema.
//!
//! The names and the rules come from the schema, so no text of the model is in them.

use agent_framework_types::JsonMap;
use serde_json::Value;

use super::convert::{Converter, MAX_DEPTH, first_missing, problem_at};
use super::parts::{field_schemas, is_named, is_unknown, item_schemas, layers, unions};

/// The place and the rule of the first value that does not fit.
pub(super) fn find_problem(value: &Value, schema: &Value) -> Option<(String, String)> {
    let converter = Converter {
        root: schema,
        reads_text: true,
    };
    Search { converter }.find(value, schema, "", 0)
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
    converter: Converter<'a>,
}

impl<'a> Search<'a> {
    fn find(
        &self,
        value: &Value,
        schema: &'a Value,
        path: &str,
        depth: usize,
    ) -> Option<(String, String)> {
        if depth > MAX_DEPTH {
            return None;
        }
        let layers = layers(schema, self.converter.root);
        let found = |rule: String| {
            let path = if path.is_empty() { "*" } else { path };
            Some((path.to_owned(), rule))
        };
        for layer in &layers {
            let rule = problem_at(value, layer).map(|problem| problem.rule());
            if let Some(rule) = rule.or_else(|| range_problem(value, layer)) {
                return found(rule);
            }
        }
        for union in unions(&layers) {
            let branch = self.converter.choose(value, union);
            let Some(branch) = branch.or_else(|| self.only_branch(value, union)) else {
                return found("has none of the allowed forms".to_owned());
            };
            let problem = self.find(value, branch, path, depth + 1);
            if problem.is_some() {
                return problem;
            }
        }
        match value {
            Value::Object(fields) => self.find_field(fields, &layers, path, depth),
            Value::Array(items) => items.iter().enumerate().find_map(|(position, item)| {
                let path = format!("{path}[{position}]");
                item_schemas(&layers, position)
                    .find_map(|schema| self.find(item, schema, &path, depth + 1))
            }),
            _ => None,
        }
    }

    /// The one part of a union that has the type of the value, for example the object of an `Option`. It can say more than the union.
    fn only_branch(&self, value: &Value, union: &'a [Value]) -> Option<&'a Value> {
        let mut fitting = union.iter().filter(|branch| {
            let layers = layers(branch, self.converter.root);
            layers
                .iter()
                .all(|layer| problem_at(value, layer).is_none())
        });
        fitting.next().filter(|_| fitting.next().is_none())
    }

    fn find_field(
        &self,
        fields: &JsonMap,
        layers: &[&'a Value],
        path: &str,
        depth: usize,
    ) -> Option<(String, String)> {
        let place = |name: &str| match path {
            "" => name.to_owned(),
            path => format!("{path}.{name}"),
        };
        if let Some(name) = first_missing(layers, fields) {
            return Some((place(name), "is required".to_owned()));
        }
        if fields.keys().any(|name| is_unknown(layers, name)) {
            return Some((place("*"), "is not a known name".to_owned()));
        }
        fields.iter().find_map(|(name, field)| {
            let shown = if is_named(layers, name) { name } else { "*" };
            field_schemas(layers, name)
                .find_map(|schema| self.find(field, schema, &place(shown), depth + 1))
        })
    }
}
