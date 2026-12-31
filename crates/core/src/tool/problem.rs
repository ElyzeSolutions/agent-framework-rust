//! Explains why arguments do not fit a schema.
//!
//! The names and the rules come from the schema, so no text of the model is in them.

use agent_framework_types::JsonMap;
use serde_json::Value;

use super::convert::{Converter, MAX_DEPTH, first_missing, problem_at};
use super::limits::broken_limit;
use super::parts::{field_schemas, is_named, is_unknown, item_schemas, layers, unions};

/// The place and the rule of the first value that does not fit.
pub(super) fn find_problem(value: &Value, schema: &Value) -> Option<(String, String)> {
    let converter = Converter {
        root: schema,
        reads_text: true,
    };
    let only_limits = false;
    Search {
        converter,
        only_limits,
    }
    .find(value, schema, "", 0)
}

/// The first value outside of a limit that the schema of a Rust type has and serde does not know, for example a length. It also finds a
/// missing name that the program marks as required although its type is an `Option`.
pub(super) fn find_broken_limit(value: &Value, schema: &Value) -> Option<(String, String)> {
    let converter = Converter {
        root: schema,
        reads_text: true,
    };
    let only_limits = true;
    Search {
        converter,
        only_limits,
    }
    .find(value, schema, "", 0)
}

struct Search<'a> {
    converter: Converter<'a>,
    /// serde took the value already, so its types and its names are right.
    only_limits: bool,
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
            let problem = problem_at(value, layer).filter(|_| !self.only_limits);
            let rule = problem.map(|problem| problem.rule());
            if let Some(rule) = rule.or_else(|| broken_limit(value, layer)) {
                return found(rule);
            }
        }
        for union in unions(&layers) {
            if self.only_limits && self.is_within_a_branch(value, union) {
                continue;
            }
            let branch = self.converter.choose(value, union);
            let Some(branch) = branch.or_else(|| self.only_branch(value, union)) else {
                if self.only_limits {
                    continue;
                }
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

    /// serde can have taken any part of the union, for example the large number of two. So one part without a broken limit is enough. An
    /// object or a list has its limits inside, and one part is enough to find them.
    fn is_within_a_branch(&self, value: &Value, union: &'a [Value]) -> bool {
        let takes = |branch| self.converter.choose(value, branch).is_some();
        let is_within = |branch: &'a Value| {
            let layers = layers(branch, self.converter.root);
            layers
                .iter()
                .all(|layer| broken_limit(value, layer).is_none())
        };
        !value.is_object()
            && !value.is_array()
            && union
                .iter()
                .any(|branch| takes(std::slice::from_ref(branch)) && is_within(branch))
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
        // A name that the schema does not have can be another name of the missing one: serde knows such an `alias`.
        let can_have_alias =
            || self.only_limits && fields.keys().any(|name| !is_named(layers, name));
        if let Some(name) = first_missing(layers, fields).filter(|_| !can_have_alias()) {
            return Some((place(name), "is required".to_owned()));
        }
        if !self.only_limits && fields.keys().any(|name| is_unknown(layers, name)) {
            return Some((place("*"), "is not a known name".to_owned()));
        }
        fields.iter().find_map(|(name, field)| {
            let shown = if is_named(layers, name) { name } else { "*" };
            field_schemas(layers, name)
                .find_map(|schema| self.find(field, schema, &place(shown), depth + 1))
        })
    }
}
