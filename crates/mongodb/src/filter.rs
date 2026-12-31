//! Filters of a list, as an expression tree of the server.
//!
//! A tree is data and no text: a value stands in `$literal`, so a text like `$name` stays a text. Only the names of the definition become
//! paths, and [`schema::check`](crate::schema::check) has refused each name that is not one plain step of a path.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::{Condition, FieldCondition, Test};
use agent_framework_vectors::{Field, FieldType};
use mongodb::bson::raw::CString;
use mongodb::bson::{Bson, Document, Regex, doc};
use serde_json::Value;

use crate::driver::{plain_bson, to_bson};
use crate::schema::{name_of, object_id};
use crate::{STORE, unsupported, wrong};

/// The field of a condition. A search and a list have the same rules for it.
pub(crate) fn field_of(condition: &FieldCondition) -> Result<&Field> {
    if !condition.path.is_empty() {
        return unsupported("MongoDB portable filters support declared top-level fields only.");
    }
    let Some(field) = &condition.field else {
        return wrong(format!(
            "Unknown MongoDB filter field '{}'.",
            condition.name
        ));
    };
    if field.as_vector().is_some() {
        return unsupported("MongoDB portable filters do not operate on vector fields.");
    }
    Ok(field)
}

/// An operand that must fit its field, for an order.
pub(crate) fn ordered(value: &Value, ty: &FieldType, name: &str) -> Result<Bson> {
    let prepared = to_bson(value, ty)?.filter(|value| *value != Bson::Null);
    prepared.ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidType,
            format!("MongoDB ordered filter operands must match field '{name}'."),
        )
    })
}

/// The operands of a list that fit the field. Null and the others can never match.
pub(crate) fn fitting(values: &[Value], ty: &FieldType) -> Result<Vec<Bson>> {
    let mut fitting = Vec::with_capacity(values.len());
    for value in values {
        fitting.extend(to_bson(value, ty)?.filter(|value| *value != Bson::Null));
    }
    Ok(fitting)
}

/// The whole condition.
pub(crate) fn translate(condition: &Condition) -> Result<Document> {
    let all = |parts: &[Condition]| {
        let parts = parts.iter().map(translate);
        parts.collect::<Result<Vec<_>>>()
    };
    Ok(match condition {
        Condition::And(parts) => doc! { "$and": all(parts)? },
        Condition::Or(parts) => doc! { "$or": all(parts)? },
        Condition::Not(part) => doc! { "$not": [translate(part)?] },
        Condition::Field(condition) => field(condition)?,
    })
}

fn literal(value: impl Into<Bson>) -> Document {
    doc! { "$literal": value.into() }
}

fn never() -> Document {
    literal(false)
}

/// The value has the type of the field. The server puts values of all types in one order, so each comparison needs it.
fn guard(ty: &FieldType, path: &str) -> Option<Document> {
    use FieldType::{Bool, Bytes, DateTime, Float, Integer, List, Text};
    let name = match ty {
        Integer => return Some(doc! { "$in": [{ "$type": path }, ["int", "long"]] }),
        List(_) => return Some(doc! { "$isArray": path }),
        Text => "string",
        Float => "double",
        Bool => "bool",
        Bytes => "binData",
        DateTime => "date",
        other if *other == object_id() => "objectId",
        _ => return None,
    };
    Some(doc! { "$eq": [{ "$type": path }, name] })
}

fn field(condition: &FieldCondition) -> Result<Document> {
    let field = field_of(condition)?;
    let path = &format!("${}", name_of(field));
    let ty = condition.ty();
    let exists = doc! { "$ne": [{ "$type": path }, "missing"] };
    match &condition.test {
        Test::Exists => return Ok(exists),
        Test::IsNull => return Ok(doc! { "$and": [exists, { "$eq": [path, Bson::Null] }] }),
        Test::IsNotNull => return Ok(doc! { "$and": [exists, { "$ne": [path, Bson::Null] }] }),
        test @ Test::Provider { .. } => return Err(test.unsupported(STORE)),
        _ => {}
    }
    let Some(guard) = guard(ty, path) else {
        return unsupported(format!(
            "MongoDB filters do not compare field '{}' of the type '{ty}'.",
            field.name()
        ));
    };
    Ok(match &condition.test {
        Test::Eq(value) => equal(value, ty, path, guard)?,
        Test::Ne(value) => {
            doc! { "$and": [exists, { "$not": [equal(value, ty, path, guard)?] }] }
        }
        Test::In(values) => one_of(values, ty, path, guard)?,
        Test::NotIn(values) => {
            doc! { "$and": [guard.clone(), { "$not": [one_of(values, ty, path, guard)?] }] }
        }
        Test::Gt(value) => compare(&[("$gt", value)], condition, path, guard)?,
        Test::Gte(value) => compare(&[("$gte", value)], condition, path, guard)?,
        Test::Lt(value) => compare(&[("$lt", value)], condition, path, guard)?,
        Test::Lte(value) => compare(&[("$lte", value)], condition, path, guard)?,
        Test::Between(from, to) => {
            compare(&[("$gte", from), ("$lte", to)], condition, path, guard)?
        }
        Test::StartsWith(text) => matches(format!("^{}", escape(text)), ty, path, guard)?,
        // `$` also fits before a line break at the end.
        Test::EndsWith(text) => matches(format!("{}\\z", escape(text)), ty, path, guard)?,
        Test::ContainsText(text) => matches(escape(text), ty, path, guard)?,
        Test::Contains(value) => one_item(std::slice::from_ref(value), condition, path, guard)?,
        Test::ContainsAny(values) => one_item(values, condition, path, guard)?,
        Test::ContainsAll(values) => {
            let values = items(values, condition)?;
            doc! { "$cond": [guard, { "$setIsSubset": [literal(values), path] }, false] }
        }
        Test::Exists | Test::IsNull | Test::IsNotNull | Test::Provider { .. } => exists,
    })
}

/// The server compares two objects with the order of their names, and JSON has no such order.
fn refuse_objects(value: &Value) -> Result<()> {
    match value {
        Value::Object(_) => unsupported(
            "MongoDB filters do not compare objects, because the server compares the order of their names too.",
        ),
        Value::Array(items) => items.iter().try_for_each(refuse_objects),
        _ => Ok(()),
    }
}

fn equal(value: &Value, ty: &FieldType, path: &str, guard: Document) -> Result<Document> {
    refuse_objects(value)?;
    let Some(value) = to_bson(value, ty)? else {
        return Ok(never());
    };
    Ok(doc! { "$and": [guard, { "$eq": [path, literal(value)] }] })
}

fn one_of(values: &[Value], ty: &FieldType, path: &str, guard: Document) -> Result<Document> {
    values.iter().try_for_each(refuse_objects)?;
    let values = fitting(values, ty)?;
    Ok(doc! { "$and": [guard, { "$in": [path, literal(values)] }] })
}

fn compare(
    parts: &[(&str, &Value)],
    condition: &FieldCondition,
    path: &str,
    guard: Document,
) -> Result<Document> {
    use FieldType::{DateTime, Float, Integer, Text};
    let ty = condition.ty();
    if !matches!(ty, Text | Integer | Float | DateTime) {
        return unsupported(format!(
            "MongoDB ordered filters do not support declared type '{ty}'."
        ));
    }
    let parts = parts.iter().map(|(operator, value)| {
        let value = ordered(value, ty, &condition.name)?;
        Ok(doc! { *operator: [path, literal(value)] })
    });
    let mut parts = parts.collect::<Result<Vec<_>>>()?;
    let comparison = match (parts.pop(), parts.is_empty()) {
        (Some(only), true) => only,
        (last, _) => {
            parts.extend(last);
            doc! { "$and": parts }
        }
    };
    Ok(doc! { "$and": [guard, comparison] })
}

/// Writes a text so that no letter has a meaning in a pattern.
fn escape(text: &str) -> String {
    let mut pattern = String::with_capacity(text.len());
    for letter in text.chars() {
        if letter == '\0' {
            // A pattern ends at a zero byte.
            pattern.push_str("\\x00");
            continue;
        }
        if r"\^$.|?*+()[]{}".contains(letter) {
            pattern.push('\\');
        }
        pattern.push(letter);
    }
    pattern
}

fn matches(pattern: String, ty: &FieldType, path: &str, guard: Document) -> Result<Document> {
    if *ty != FieldType::Text {
        return Err(Error::new(
            ErrorKind::InvalidType,
            "MongoDB literal text filters require a declared scalar string field.",
        ));
    }
    let text = |text: String| {
        CString::try_from(text).map_err(|error| {
            Error::new(
                ErrorKind::InvalidValue,
                "The text of a filter is not possible.",
            )
            .with_source(error)
        })
    };
    let regex = Regex {
        pattern: text(pattern)?,
        options: text(String::new())?,
    };
    Ok(doc! {
        "$cond": [guard, { "$regexMatch": { "input": path, "regex": regex } }, false]
    })
}

/// The operands for the items of a list. One of another type stays as it is: then it is equal to nothing.
fn items(values: &[Value], condition: &FieldCondition) -> Result<Vec<Bson>> {
    if !matches!(condition.ty(), FieldType::List(_)) {
        return Err(Error::new(
            ErrorKind::InvalidType,
            "MongoDB collection filters require a field declared as list.",
        ));
    }
    let item = |value: &Value| {
        refuse_objects(value)?;
        match to_bson(value, condition.item_type())? {
            Some(value) => Ok(value),
            None => plain_bson(value),
        }
    };
    values.iter().map(item).collect()
}

fn one_item(
    values: &[Value],
    condition: &FieldCondition,
    path: &str,
    guard: Document,
) -> Result<Document> {
    let values = items(values, condition)?;
    let is_one = doc! { "$in": ["$$item", literal(values)] };
    let any = doc! { "$map": { "input": path, "as": "item", "in": is_one } };
    Ok(doc! { "$cond": [guard, { "$anyElementTrue": any }, false] })
}
