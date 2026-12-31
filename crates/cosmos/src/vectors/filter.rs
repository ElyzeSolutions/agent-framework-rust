//! Filters in the query language of the service.
//!
//! A name becomes a text between brackets in [`access`]. A value never comes into the text: [`Parameters::add`] is the only place for it.

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_vectors::FieldType;
use agent_framework_vectors::store::{Condition, FieldCondition, Test};
use serde_json::{Value, json};

use super::names::access;
use super::{STORE, unsupported, wrong};

/// The service keeps each number as a 64 bit float. A bigger whole number would lose digits.
pub(super) const LARGEST_WHOLE: u64 = (1 << 53) - 1;
const NEVER: &str = "false";

/// The values of a query. Each one has its number in its name.
#[derive(Debug, Default)]
pub(super) struct Parameters(pub(super) Vec<(String, Value)>);

impl Parameters {
    pub(super) fn add(&mut self, kind: &str, value: impl Into<Value>) -> String {
        let name = format!("@{kind}_{}", self.0.len());
        self.0.push((name.clone(), value.into()));
        name
    }
}

/// True for a whole number that loses no digit. Another number fits always.
pub(super) fn is_exact(number: &serde_json::Number) -> bool {
    let whole = number
        .as_i64()
        .map(i64::unsigned_abs)
        .or_else(|| number.as_u64());
    whole.is_none_or(|whole| whole <= LARGEST_WHOLE)
}

/// Text, yes or no, and numbers. Null only in a list.
fn check_scalar(value: &Value, is_in_list: bool) -> Result<()> {
    match value {
        Value::Null if is_in_list => Ok(()),
        Value::String(_) | Value::Bool(_) => Ok(()),
        Value::Number(number) if is_exact(number) => Ok(()),
        Value::Number(_) => {
            wrong("Cosmos integer filter values must fit exactly in IEEE 754 binary64.")
        }
        _ => unsupported("Cosmos filters support only scalar string, boolean, and numeric values."),
    }
}

/// The types that the service compares as the framework does. A date is a text there, and two texts can be the same moment.
fn check_type(ty: &FieldType, name: &str) -> Result<()> {
    use FieldType::{Bool, Float, Integer, Json, List, Text};
    if matches!(ty, Text | Integer | Float | Bool | Json | List(_)) {
        return Ok(());
    }
    unsupported(format!(
        "Cosmos filters do not compare the field '{name}' of the type '{ty}'."
    ))
}

fn fits(value: &Value, ty: &FieldType) -> bool {
    match ty {
        FieldType::Json => true,
        FieldType::Text => value.is_string(),
        FieldType::Bool => value.is_boolean(),
        // 2 and 2.0 are the same number for the service.
        FieldType::Integer | FieldType::Float => value.is_number(),
        _ => false,
    }
}

/// The whole condition of a query.
pub(super) fn translate(condition: &Condition, parameters: &mut Parameters) -> Result<String> {
    let mut all = |parts: &[Condition], word: &str| {
        let parts = parts.iter().map(|part| translate(part, parameters));
        let parts = parts.collect::<Result<Vec<_>>>()?;
        Ok(format!("({})", parts.join(word)))
    };
    match condition {
        Condition::And(parts) => all(parts, " AND "),
        Condition::Or(parts) => all(parts, " OR "),
        Condition::Not(part) => Ok(format!("(NOT {})", translate(part, parameters)?)),
        Condition::Field(condition) => field(condition, parameters),
    }
}

fn field(condition: &FieldCondition, parameters: &mut Parameters) -> Result<String> {
    if !condition.path.is_empty() {
        return unsupported("The Cosmos store does not support nested portable filter paths.");
    }
    let Some(field) = &condition.field else {
        return wrong(format!("Unknown Cosmos filter field '{}'.", condition.name));
    };
    if field.as_vector().is_some() {
        return unsupported("Cosmos vector fields cannot be used in portable filters.");
    }
    if !field.is_key() && !field.is_indexed() {
        return wrong(format!(
            "Cosmos filter field '{}' is excluded from indexing.",
            field.name()
        ));
    }
    let (x, ty) = (access(field.storage_name())?, condition.ty());
    let has_value = format!("IS_DEFINED({x}) AND NOT IS_NULL({x})");
    let mut ordered =
        |parts: &[(&str, &Value)]| compare(&x, &has_value, condition, parts, parameters);
    match &condition.test {
        Test::Exists => Ok(format!("IS_DEFINED({x})")),
        Test::IsNull => Ok(format!("(IS_DEFINED({x}) AND IS_NULL({x}))")),
        Test::IsNotNull => Ok(format!("({has_value})")),
        Test::Eq(value) => {
            check_scalar(value, false)?;
            check_type(ty, field.name())?;
            if !fits(value, ty) {
                return Ok(NEVER.to_owned());
            }
            let name = parameters.add("filter", value.clone());
            Ok(format!("({has_value} AND {x} = {name})"))
        }
        Test::Ne(value) => {
            check_scalar(value, false)?;
            check_type(ty, field.name())?;
            if !fits(value, ty) {
                return Ok(format!("IS_DEFINED({x})"));
            }
            let name = parameters.add("filter", value.clone());
            Ok(format!(
                "(IS_DEFINED({x}) AND (IS_NULL({x}) OR {x} != {name}))"
            ))
        }
        Test::Gt(value) => ordered(&[(">", value)]),
        Test::Gte(value) => ordered(&[(">=", value)]),
        Test::Lt(value) => ordered(&[("<", value)]),
        Test::Lte(value) => ordered(&[("<=", value)]),
        Test::Between(from, to) => ordered(&[(">=", from), ("<=", to)]),
        Test::In(values) | Test::NotIn(values) => {
            check_type(ty, field.name())?;
            values
                .iter()
                .try_for_each(|value| check_scalar(value, true))?;
            let is_in = matches!(condition.test, Test::In(_));
            if values.is_empty() {
                return Ok(if is_in {
                    NEVER.to_owned()
                } else {
                    format!("({has_value})")
                });
            }
            let not = if is_in { "" } else { "NOT " };
            let name = parameters.add("filter", json!(values));
            Ok(format!(
                "({has_value} AND {not}ARRAY_CONTAINS({name}, {x}))"
            ))
        }
        Test::Contains(value) => items(&x, condition, std::slice::from_ref(value), parameters),
        Test::ContainsAny(values) if values.is_empty() => {
            items(&x, condition, values, parameters)?;
            Ok(NEVER.to_owned())
        }
        Test::ContainsAll(values) if values.is_empty() => {
            items(&x, condition, values, parameters)?;
            Ok(format!("IS_ARRAY({x})"))
        }
        Test::ContainsAny(values) | Test::ContainsAll(values) => {
            items(&x, condition, values, parameters)
        }
        Test::StartsWith(text) => part_of_text("STARTSWITH", &x, text, ty, parameters),
        Test::EndsWith(text) => part_of_text("ENDSWITH", &x, text, ty, parameters),
        Test::ContainsText(text) => part_of_text("CONTAINS", &x, text, ty, parameters),
        test @ Test::Provider { .. } => Err(test.unsupported(STORE)),
    }
}

/// The field has a value on the right side of each operand.
fn compare(
    x: &str,
    has_value: &str,
    condition: &FieldCondition,
    parts: &[(&str, &Value)],
    parameters: &mut Parameters,
) -> Result<String> {
    let ty = condition.ty();
    if !matches!(ty, FieldType::Text | FieldType::Integer | FieldType::Float) {
        return unsupported("Cosmos ordered filters require a declared string or numeric field.");
    }
    let mut all = vec![has_value.to_owned()];
    for (operator, value) in parts {
        check_scalar(value, false)?;
        if !fits(value, ty) {
            return Err(Error::new(
                ErrorKind::InvalidType,
                format!(
                    "Cosmos ordered filter value is incompatible with field '{}'.",
                    condition.name
                ),
            ));
        }
        let name = parameters.add("filter", (*value).clone());
        all.push(format!("{x} {operator} {name}"));
    }
    Ok(format!("({})", all.join(" AND ")))
}

/// The list in a field has these items: all of them for `contains_all`, else one of them.
fn items(
    x: &str,
    condition: &FieldCondition,
    values: &[Value],
    parameters: &mut Parameters,
) -> Result<String> {
    if !matches!(condition.ty(), FieldType::List(_)) {
        return unsupported(
            "Cosmos collection membership filters require a declared collection field.",
        );
    }
    check_type(condition.item_type(), &condition.name)?;
    values
        .iter()
        .try_for_each(|value| check_scalar(value, true))?;
    let parts: Vec<_> = values
        .iter()
        .map(|value| {
            let name = parameters.add("filter", value.clone());
            format!("ARRAY_CONTAINS({x}, {name})")
        })
        .collect();
    let word = if matches!(condition.test, Test::ContainsAll(_)) {
        " AND "
    } else {
        " OR "
    };
    Ok(format!("(IS_ARRAY({x}) AND ({}))", parts.join(word)))
}

fn part_of_text(
    function: &str,
    x: &str,
    text: &str,
    ty: &FieldType,
    parameters: &mut Parameters,
) -> Result<String> {
    if *ty != FieldType::Text {
        return unsupported("Cosmos string filters require a declared string field.");
    }
    let name = parameters.add("filter", text);
    Ok(format!("(IS_STRING({x}) AND {function}({x}, {name}))"))
}
