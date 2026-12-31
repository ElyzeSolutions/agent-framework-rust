//! Which component shows which other ones.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::catalog::Catalog;

/// The most circles that one check reports. More of them do not help the model, and a hostile answer could have very many.
const MAX_CIRCLES: usize = 20;

/// One reference of a component: the field, and the id of the other component.
pub(super) struct Reference<'a> {
    pub(super) field: String,
    pub(super) id: &'a str,
}

/// The references of a component.
///
/// The fields `child` and `children` always are references. Other fields count only when the catalog marks them with the format
/// `componentRef` or `componentRefList`: a text that is data looks the same as a text that is a reference.
pub(super) fn references<'a>(
    component: &'a Value,
    catalog: Option<&Catalog>,
) -> Vec<Reference<'a>> {
    let mut found = Found(Vec::new());
    found.add_one("child", component.get("child"));
    found.add_list("children", component.get("children"));
    let name = component.get("component").and_then(Value::as_str);
    let schema = name.and_then(|name| catalog?.schema(name));
    let fields = schema.and_then(|schema| schema.get("properties")?.as_object());
    for (field, schema) in fields.into_iter().flatten() {
        if field == "child" || field == "children" {
            continue;
        }
        let value = component.get(field);
        if found.add_marked(field, schema, value) {
            continue;
        }
        let is_list = schema.get("type").and_then(Value::as_str) == Some("array");
        let parts = schema
            .get("items")
            .and_then(|items| items.get("properties")?.as_object());
        let (true, Some(parts), Some(Value::Array(items))) = (is_list, parts, value) else {
            continue;
        };
        for (place, item) in items.iter().enumerate() {
            for (part, schema) in parts {
                found.add_marked(&format!("{field}[{place}].{part}"), schema, item.get(part));
            }
        }
    }
    found.0
}

struct Found<'a>(Vec<Reference<'a>>);

impl<'a> Found<'a> {
    /// Adds the references of a field that the catalog marks. The answer is `false` for a field without a mark.
    fn add_marked(&mut self, field: &str, schema: &Value, value: Option<&'a Value>) -> bool {
        match schema.get("format").and_then(Value::as_str) {
            Some("componentRef") => self.add_one(field, value),
            Some("componentRefList") => self.add_list(field, value),
            _ => return false,
        }
        true
    }

    /// A single reference can also be a list. Then all its items have the name of the field.
    fn add_one(&mut self, field: &str, value: Option<&'a Value>) {
        match value {
            Some(Value::Array(items)) => items.iter().for_each(|item| self.add(field, item)),
            Some(value) => self.add(field, value),
            None => {}
        }
    }

    fn add_list(&mut self, field: &str, value: Option<&'a Value>) {
        let Some(Value::Array(items)) = value else {
            self.add_one(field, value);
            return;
        };
        for (place, item) in items.iter().enumerate() {
            self.add_one(&format!("{field}[{place}]"), Some(item));
        }
    }

    /// A reference is an id, or a template with the id of its component.
    fn add(&mut self, field: &str, value: &'a Value) {
        let id = value
            .as_str()
            .or_else(|| value.get("componentId")?.as_str());
        self.0.extend(id.map(|id| Reference {
            field: field.to_owned(),
            id,
        }));
    }
}

/// Finds components that show themselves, also over other ones. Such a surface never ends.
///
/// Each circle starts with its smallest id, so the same circle has one form. The search has its own stack: a very deep surface must
/// not use up the one of the thread.
pub(super) fn circles(components: &[Value], catalog: Option<&Catalog>) -> Vec<Vec<String>> {
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut order = Vec::new();
    for component in components {
        let Some(id) = component.get("id").and_then(Value::as_str) else {
            continue;
        };
        let mut seen = HashSet::new();
        let ids = references(component, catalog).into_iter().map(|it| it.id);
        let ids = ids.filter(|id| seen.insert(*id)).collect();
        if children.insert(id, ids).is_none() {
            order.push(id);
        }
    }
    let mut done: HashSet<&str> = HashSet::new();
    let mut found: Vec<Vec<String>> = Vec::new();
    let mut known: HashSet<Vec<String>> = HashSet::new();
    for start in order {
        if done.contains(start) {
            continue;
        }
        // The way from the start to the current component, with the next child of each one.
        let mut way: Vec<(&str, usize)> = vec![(start, 0)];
        let mut places: HashMap<&str, usize> = HashMap::from([(start, 0)]);
        while let Some((id, next)) = way.last_mut() {
            let id = *id;
            let child = children.get(id).and_then(|children| children.get(*next));
            *next += 1;
            let Some(child) = child.copied() else {
                done.insert(id);
                places.remove(id);
                way.pop();
                continue;
            };
            if let Some(place) = places.get(child) {
                let circle = way.iter().skip(*place).map(|(id, _)| (*id).to_owned());
                let circle = from_smallest(circle.collect());
                if known.insert(circle.clone()) {
                    found.push(circle);
                }
                if found.len() == MAX_CIRCLES {
                    return found;
                }
            } else if !done.contains(child) {
                places.insert(child, way.len());
                way.push((child, 0));
            }
        }
    }
    found
}

fn from_smallest(mut circle: Vec<String>) -> Vec<String> {
    let smallest = circle.iter().enumerate().min_by_key(|(_, id)| *id);
    let place = smallest.map_or(0, |(place, _)| place);
    circle.rotate_left(place);
    circle
}
