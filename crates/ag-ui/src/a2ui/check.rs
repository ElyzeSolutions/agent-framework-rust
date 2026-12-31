//! Checks the components of a surface before a person sees them.

use std::collections::HashSet;

use agent_framework_core::types::JsonMap;
use serde::Serialize;
use serde_json::Value;

use super::catalog::Catalog;
use super::references::{circles, references};

/// One mistake in the components of a surface. The model reads it and tries again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct A2uiProblem {
    /// The kind of the mistake, for example `unknown_component`.
    pub code: &'static str,
    /// The place, for example `components[2].child`.
    pub path: String,
    /// The mistake in words.
    pub message: String,
}

impl A2uiProblem {
    pub(super) fn new(
        code: &'static str,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            path: path.into(),
            message: message.into(),
        }
    }
}

/// Checks the components of a surface. An empty answer means that they are right.
///
/// The structure always counts: ids, types, references, and paths into the data. With a catalog, also the types and the required
/// properties count. A path without a slash at its start belongs to an item of a list, and nobody can check it here.
///
/// The catalog has the field `components`: an object with a schema for each name, or a list of objects with a `name`.
#[must_use]
pub fn check_a2ui_components(
    components: &[Value],
    data: &JsonMap,
    catalog: Option<&JsonMap>,
) -> Vec<A2uiProblem> {
    check(components, data, catalog.and_then(Catalog::read).as_ref())
}

pub(super) fn check(
    components: &[Value],
    data: &JsonMap,
    catalog: Option<&Catalog>,
) -> Vec<A2uiProblem> {
    if components.is_empty() {
        let text = "A2UI components must be a non-empty array";
        return vec![A2uiProblem::new("empty_components", "components", text)];
    }
    let mut problems = Vec::new();
    let mut ids = HashSet::new();
    for id in components.iter().filter_map(id_of) {
        if !ids.insert(id) {
            problems.push(A2uiProblem::new(
                "duplicate_id",
                format!("components[id={id}]"),
                format!("Duplicate component id '{id}'"),
            ));
        }
    }
    for (index, component) in components.iter().enumerate() {
        check_names(index, component, &mut problems);
        check_type(index, component, catalog, &mut problems);
        for reference in references(component, catalog) {
            if !ids.contains(reference.id) {
                problems.push(A2uiProblem::new(
                    "unresolved_child",
                    format!("components[{index}].{}", reference.field),
                    format!(
                        "Child reference '{}' does not match any component id",
                        reference.id
                    ),
                ));
            }
        }
        for path in paths(component) {
            if !is_in_data(path, data) {
                problems.push(A2uiProblem::new(
                    "unresolved_binding",
                    format!("components[{index}]"),
                    format!("Binding path '{path}' does not resolve in the data model"),
                ));
            }
        }
    }
    for circle in circles(components, catalog) {
        let first = circle.first().cloned().unwrap_or_default();
        let chain = circle.join(" -> ");
        problems.push(A2uiProblem::new(
            "child_cycle",
            format!("components[id={first}]"),
            format!("Child reference cycle detected: {chain} -> {first}"),
        ));
    }
    if !ids.contains("root") {
        let text = "No component has id 'root'";
        problems.push(A2uiProblem::new("no_root", "components", text));
    }
    problems
}

fn id_of(component: &Value) -> Option<&str> {
    component.get("id")?.as_str()
}

fn type_of(component: &Value) -> Option<&str> {
    component.get("component")?.as_str()
}

fn check_names(index: usize, component: &Value, problems: &mut Vec<A2uiProblem>) {
    let is_missing = |name: Option<&str>| name.is_none_or(str::is_empty);
    if is_missing(id_of(component)) {
        problems.push(A2uiProblem::new(
            "missing_id",
            format!("components[{index}].id"),
            format!("Component at index {index} is missing a string 'id'"),
        ));
    }
    if is_missing(type_of(component)) {
        problems.push(A2uiProblem::new(
            "missing_component_type",
            format!("components[{index}].component"),
            format!("Component at index {index} is missing a string 'component' type"),
        ));
    }
}

fn check_type(
    index: usize,
    component: &Value,
    catalog: Option<&Catalog>,
    problems: &mut Vec<A2uiProblem>,
) {
    let (Some(catalog), Some(name)) = (catalog, type_of(component)) else {
        return;
    };
    let Some(schema) = catalog.schema(name) else {
        problems.push(A2uiProblem::new(
            "unknown_component",
            format!("components[{index}].component"),
            format!("Component type '{name}' is not in the catalog"),
        ));
        return;
    };
    let required = schema.get("required").and_then(Value::as_array);
    for property in required.into_iter().flatten().filter_map(Value::as_str) {
        if component.get(property).is_none() {
            problems.push(A2uiProblem::new(
                "missing_required_prop",
                format!("components[{index}].{property}"),
                format!("Component '{name}' (index {index}) is missing required prop '{property}'"),
            ));
        }
    }
}

/// The paths into the data that a component reads, at each depth.
fn paths(component: &Value) -> Vec<&str> {
    let mut found = Vec::new();
    let mut open = vec![component];
    while let Some(value) = open.pop() {
        match value {
            Value::Array(items) => open.extend(items.iter().rev()),
            Value::Object(fields) => {
                let path = fields.get("path").and_then(Value::as_str);
                found.extend(path.filter(|path| path.starts_with('/')));
                let others = fields.iter().filter(|(name, _)| *name != "path");
                let others: Vec<_> = others.map(|(_, value)| value).collect();
                open.extend(others.into_iter().rev());
            }
            _ => {}
        }
    }
    found
}

fn is_in_data(path: &str, data: &JsonMap) -> bool {
    let mut names = path.split('/').filter(|name| !name.is_empty());
    let Some(first) = names.next() else {
        return true;
    };
    let mut place = data.get(first);
    for name in names {
        place = match place {
            Some(Value::Object(fields)) => fields.get(name),
            Some(Value::Array(items)) => name.parse().ok().and_then(|at: usize| items.get(at)),
            _ => None,
        };
    }
    place.is_some()
}
