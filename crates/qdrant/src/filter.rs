//! Filters in the form of Qdrant. It is JSON, so a value is always only a value.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::{Condition, FieldCondition, Test};
use agent_framework_vectors::{FieldType, Key};
use serde_json::{Value, json};

use crate::STORE;
use crate::point;

/// The server compares ranges as 64 bit floats. A bigger whole number would match its neighbors too.
const LARGEST_EXACT: f64 = 9_007_199_254_740_991.0;

fn unsupported<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported, text))
}

/// The whole filter of a request.
pub(crate) fn translate(condition: &Condition) -> Result<Value> {
    Ok(json!({ "must": [convert(condition)?] }))
}

fn convert(condition: &Condition) -> Result<Value> {
    let all = |parts: &[Condition]| parts.iter().map(convert).collect::<Result<Vec<_>>>();
    match condition {
        Condition::And(parts) => Ok(json!({ "must": all(parts)? })),
        Condition::Or(parts) => Ok(json!({ "should": all(parts)? })),
        Condition::Not(part) => Ok(json!({ "must_not": [convert(part)?] })),
        Condition::Field(condition) => field(condition),
    }
}

fn never() -> Value {
    json!({ "has_id": [] })
}

fn is_there(name: &str) -> Value {
    // `is_empty` does not see the difference between null, an empty list and a missing field. This does.
    json!({ "key": name, "values_count": { "gte": 0 } })
}

fn is_null(name: &str) -> Value {
    json!({ "is_null": { "key": name } })
}

fn has_value(name: &str) -> Value {
    json!({ "must": [is_there(name)], "must_not": [is_null(name)] })
}

fn field(condition: &FieldCondition) -> Result<Value> {
    let known = condition
        .field
        .as_ref()
        .filter(|_| condition.path.is_empty());
    let Some(known) = known else {
        return unsupported("Qdrant filters support declared top-level logical fields only.");
    };
    if known.is_key() {
        return key(condition);
    }
    if known.as_vector().is_some() {
        return unsupported("Portable Qdrant filters do not operate on vector fields.");
    }
    let (name, ty) = (condition.storage_name(), condition.ty());
    let one_of = |values: &[Value], is_item: bool| {
        let parts = values.iter().map(|value| equals(name, value, ty, is_item));
        parts.collect::<Result<Vec<_>>>()
    };
    let range = |limits: &[(&str, &Value)]| range(name, ty, limits);
    Ok(match &condition.test {
        Test::Exists => is_there(name),
        Test::IsNull => is_null(name),
        Test::IsNotNull => has_value(name),
        Test::Eq(value) => equals(name, value, ty, false)?,
        Test::Ne(value) => {
            json!({ "must": [is_there(name)], "must_not": [equals(name, value, ty, false)?] })
        }
        Test::Gt(value) => range(&[("gt", value)])?,
        Test::Gte(value) => range(&[("gte", value)])?,
        Test::Lt(value) => range(&[("lt", value)])?,
        Test::Lte(value) => range(&[("lte", value)])?,
        Test::Between(from, to) => range(&[("gte", from), ("lte", to)])?,
        Test::In(values) => json!({ "must": [has_value(name), any(&one_of(values, false)?)] }),
        Test::NotIn(values) => {
            json!({ "must": [has_value(name)], "must_not": [any(&one_of(values, false)?)] })
        }
        Test::Contains(_) | Test::ContainsAny(_) | Test::ContainsAll(_)
            if !matches!(ty, FieldType::List(_)) =>
        {
            return unsupported(
                "Qdrant collection membership requires a declared collection field type.",
            );
        }
        Test::Contains(value) => any(&one_of(std::slice::from_ref(value), true)?),
        Test::ContainsAny(values) => any(&one_of(values, true)?),
        Test::ContainsAll(values) => {
            let mut parts = vec![has_value(name)];
            parts.extend(one_of(values, true)?);
            json!({ "must": parts })
        }
        test @ (Test::StartsWith(_)
        | Test::EndsWith(_)
        | Test::ContainsText(_)
        | Test::Provider { .. }) => return Err(test.unsupported(STORE)),
    })
}

fn any(parts: &[Value]) -> Value {
    if parts.is_empty() {
        return never();
    }
    json!({ "should": parts })
}

/// `is_item`: one item of the list in the field must be equal.
fn equals(name: &str, value: &Value, ty: &FieldType, is_item: bool) -> Result<Value> {
    use FieldType::{Bool, DateTime, Float, Integer, Text, Uuid};
    if value.is_null() {
        if is_item {
            return unsupported(
                "Qdrant collection membership with a null operand is not supported.",
            );
        }
        return Ok(is_null(name));
    }
    if value.is_array() || value.is_object() {
        return unsupported("Qdrant equality and membership operands must be JSON scalars.");
    }
    let same = |value: Value| json!({ "key": name, "match": { "value": value } });
    if !is_item {
        let fits = match ty {
            Text => value.is_string(),
            Bool => value.is_boolean(),
            Integer | Float => value.is_number(),
            DateTime => return range(name, ty, &[("gte", value), ("lte", value)]),
            // The store writes a UUID in this form.
            Uuid => {
                let uuid = value
                    .as_str()
                    .and_then(|text| uuid::Uuid::parse_str(text).ok());
                return Ok(uuid.map_or_else(never, |uuid| same(json!(uuid.to_string()))));
            }
            _ => {
                return unsupported(format!(
                    "Qdrant scalar equality requires a text, bool, integer, float, datetime or uuid field; '{name}' has '{ty}'."
                ));
            }
        };
        if !fits {
            return Ok(never());
        }
        if *ty == Integer {
            let whole = value.as_i64().or_else(|| i64::try_from(whole(value)?).ok());
            return Ok(whole.map_or_else(never, |number| same(json!(number))));
        }
    }
    if value.is_number() {
        // A range finds whole numbers and floats, and never a bool.
        let number = exact(value)?;
        return Ok(json!({ "key": name, "range": { "gte": number, "lte": number } }));
    }
    Ok(same(value.clone()))
}

fn range(name: &str, ty: &FieldType, limits: &[(&str, &Value)]) -> Result<Value> {
    let mut range = agent_framework_types::JsonMap::new();
    for (limit, value) in limits {
        let value = match ty {
            FieldType::Integer | FieldType::Float => json!(exact(value)?),
            // The framework has checked that it is a time.
            FieldType::DateTime => (*value).clone(),
            _ => {
                return unsupported(
                    "Qdrant ordered comparisons require a declared integer, float or datetime field.",
                );
            }
        };
        range.insert((*limit).to_owned(), value);
    }
    Ok(json!({ "key": name, "range": range }))
}

/// A number that the server compares without a loss of digits.
fn exact(value: &Value) -> Result<f64> {
    let Some(number) = value.as_f64() else {
        return Err(Error::new(
            ErrorKind::InvalidType,
            "Qdrant ordered filters require numeric operands, not booleans.",
        ));
    };
    if number.abs() > LARGEST_EXACT {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "Qdrant numeric range operands must be within +/- (2**53-1) to compare integers exactly.",
        ));
    }
    Ok(number)
}

/// The whole number of a JSON number, also when it is written as `1.0`.
fn whole(value: &Value) -> Option<i128> {
    if let Some(number) = value.as_i64() {
        return Some(number.into());
    }
    if let Some(number) = value.as_u64() {
        return Some(number.into());
    }
    let number = value.as_f64()?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the number is whole, and the limits are far inside of the type"
    )]
    (number.fract() == 0.0 && number.abs() < 1e30).then_some(number as i128)
}

/// The id for a value of a filter. `None`: no point can have it.
fn key_id(value: &Value, ty: &FieldType) -> Option<Value> {
    match value {
        Value::Number(_) if matches!(ty, FieldType::Integer | FieldType::Json) => {
            u64::try_from(whole(value)?)
                .ok()
                .map(|number| json!(number))
        }
        Value::String(text) if *ty != FieldType::Integer => {
            point::id(&Key::Text(text.clone())).ok()
        }
        _ => None,
    }
}

fn key(condition: &FieldCondition) -> Result<Value> {
    let ty = condition.ty();
    let ids = |values: &[Value]| {
        let ids: Vec<_> = values
            .iter()
            .filter_map(|value| key_id(value, ty))
            .collect();
        json!({ "has_id": ids })
    };
    let not = |condition: Value| json!({ "must_not": [condition] });
    Ok(match &condition.test {
        Test::Exists | Test::IsNotNull => not(never()),
        Test::IsNull => never(),
        Test::Eq(value) => ids(std::slice::from_ref(value)),
        Test::Ne(value) => not(ids(std::slice::from_ref(value))),
        Test::In(values) => ids(values),
        Test::NotIn(values) => not(ids(values)),
        test => {
            return unsupported(format!(
                "Qdrant key filters do not support the operator '{}'.",
                test.operator()
            ));
        }
    })
}
