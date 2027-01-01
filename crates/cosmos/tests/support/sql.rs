//! The small part of the query language that the stores use. A query that it does not know is an error, so no test passes by luck.

use std::cmp::Ordering;

use serde_json::{Map, Value, json};

pub fn run<'a>(
    text: &str,
    parameters: &Value,
    documents: impl Iterator<Item = &'a Value>,
) -> Vec<Value> {
    let parameter = |name: &str| -> Value {
        let all = parameters.as_array().unwrap();
        let found = all.iter().find(|parameter| parameter["name"] == name);
        found.unwrap_or_else(|| panic!("no parameter {name}"))["value"].clone()
    };
    let rest = text.strip_prefix("SELECT ").unwrap();
    let (select, rest) = rest.split_once(" FROM c WHERE ").unwrap();
    let (conditions, order) = match rest.split_once(" ORDER BY ") {
        Some((conditions, order)) => (conditions, Some(order)),
        None => (rest, None),
    };
    let conditions: Vec<_> = conditions.split(" AND ").collect();
    let fits = |document: &&Value| {
        let holds = |condition: &&str| holds(condition, document, &parameter);
        conditions.iter().all(holds)
    };
    let mut found: Vec<Value> = documents.filter(fits).cloned().collect();
    let score = |document: &Value| similarity(&document["embedding"], &parameter("@embedding"));
    match order {
        None => {}
        Some("VectorDistance(c.embedding, @embedding)") => {
            found.sort_by(|a, b| score(b).total_cmp(&score(a)));
        }
        Some(order) => {
            let (field, direction) = order.split_once(' ').unwrap();
            // Equal keys keep the order of writing in both directions.
            found.sort_by(|a, b| {
                let ordering = compare(field_of(a, field), field_of(b, field));
                match direction {
                    "ASC" => ordering,
                    "DESC" => ordering.reverse(),
                    other => panic!("the fake does not know {other}"),
                }
            });
        }
    }
    let select = match select.strip_prefix("TOP ") {
        Some(rest) => {
            let (count, rest) = rest.split_once(' ').unwrap();
            found.truncate(count.parse().unwrap());
            rest
        }
        None => select,
    };
    match select {
        "VALUE COUNT(1)" => return vec![json!(found.len())],
        "*" => return found,
        _ => {}
    }
    if let Some(field) = select.strip_prefix("DISTINCT VALUE ") {
        let mut values = Vec::new();
        for document in &found {
            let value = field_of(document, field).clone();
            if !values.contains(&value) {
                values.push(value);
            }
        }
        return values;
    }
    let project = |document: &Value| {
        let mut out = Map::new();
        for field in select.replace("(c.embedding, @embedding)", "").split(", ") {
            if field == "VectorDistance AS similarity_score" {
                out.insert("similarity_score".into(), json!(score(document)));
            } else if let Some(value) = document.get(field.strip_prefix("c.").unwrap()) {
                out.insert(field[2..].into(), value.clone());
            }
        }
        Value::Object(out)
    };
    found.iter().map(project).collect()
}

const OTHER_FORM: &str = "(NOT ENDSWITH(c.timestamp, '+00:00') OR NOT CONTAINS(c.timestamp, 'T'))";

fn holds(condition: &str, document: &Value, parameter: &dyn Fn(&str) -> Value) -> bool {
    if condition == OTHER_FORM {
        let text = document["timestamp"].as_str();
        return text.is_some_and(|text| !text.ends_with("+00:00") || !text.contains('T'));
    }
    if condition == "c.timestamp >= @floor" {
        let (text, floor) = (document["timestamp"].as_str(), parameter("@floor"));
        return text.is_some() && text >= floor.as_str();
    }
    if condition == "(NOT IS_DEFINED(c.superseded_by) OR IS_NULL(c.superseded_by))" {
        return document.get("superseded_by").is_none_or(Value::is_null);
    }
    if let Some(field) = condition.strip_prefix("NOT IS_DEFINED(") {
        let field = field.trim_end_matches(')').strip_prefix("c.").unwrap();
        return document.get(field).is_none();
    }
    if let Some(inside) = condition.strip_prefix("ARRAY_CONTAINS(") {
        let (list, field) = inside.trim_end_matches(')').split_once(", ").unwrap();
        let list = parameter(list);
        return list.as_array().unwrap().contains(field_of(document, field));
    }
    for (sign, order) in [(" >= ", Ordering::Greater), (" <= ", Ordering::Less)] {
        if let Some((field, name)) = condition.split_once(sign) {
            let value = field_of(document, field).as_f64();
            let found = value.and_then(|value| value.partial_cmp(&parameter(name).as_f64()?));
            return found.is_some_and(|found| found == order || found.is_eq());
        }
    }
    if let Some((field, name)) = condition.split_once(" < ") {
        let (value, limit) = (field_of(document, field).as_f64(), parameter(name).as_f64());
        return value.zip(limit).is_some_and(|(value, limit)| value < limit);
    }
    let (field, name) = condition.split_once(" = ").unwrap();
    *field_of(document, field) == parameter(name)
}

fn field_of<'a>(document: &'a Value, field: &str) -> &'a Value {
    &document[field
        .strip_prefix("c.")
        .unwrap_or_else(|| panic!("the fake does not know {field}"))]
}

fn compare(a: &Value, b: &Value) -> Ordering {
    match (a.as_i64(), b.as_i64()) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => a.as_str().cmp(&b.as_str()),
    }
}

/// The cosine.
fn similarity(a: &Value, b: &Value) -> f64 {
    let read = |list: &Value| -> Vec<f64> {
        let list = list.as_array().cloned().unwrap_or_default();
        list.iter().map(|value| value.as_f64().unwrap()).collect()
    };
    let (a, b) = (read(a), read(b));
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let length = (dot(&a, &a) * dot(&b, &b)).sqrt();
    if length == 0.0 {
        0.0
    } else {
        dot(&a, &b) / length
    }
}
