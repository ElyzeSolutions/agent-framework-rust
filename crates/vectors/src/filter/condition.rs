//! The checked form of a filter, for a store.

use agent_framework_types::{Error, ErrorKind, Result};
use serde_json::Value;

use super::{Filter, FilterValue, Operator, check};
use crate::definition::{Definition, Field, FieldType};
use crate::scalar::Scalar;

/// A checked filter, for a store.
///
/// It has no `non_exhaustive`: a new kind of condition must be a compile error in each store that does not know it.
///
/// A store turns it into its own query. It sends each value as a parameter of its driver or as data of the request. It never puts a value
/// into a query text.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    /// A test of one field.
    Field(Box<FieldCondition>),
    /// All must be true. There is at least one.
    And(Vec<Condition>),
    /// At least one must be true. There is at least one.
    Or(Vec<Condition>),
    /// The condition must not be true.
    Not(Box<Condition>),
}

/// A test of one field.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FieldCondition {
    /// The field of the definition. `None` inside of a condition for the values of a field, see [`ProviderValue::Condition`].
    pub field: Option<Field>,
    /// The name as the program wrote it.
    pub name: String,
    /// The names after the first dot. Empty for the field itself. A store that has no nested values refuses it.
    pub path: Vec<String>,
    /// The test with its values.
    pub test: Test,
}

impl FieldCondition {
    /// The name in the store, without the path.
    #[must_use]
    pub fn storage_name(&self) -> &str {
        let written = || self.name.split('.').next().unwrap_or(&self.name);
        self.field
            .as_ref()
            .map_or_else(written, Field::storage_name)
    }

    /// The type of the values. For a list it is the type of the list.
    #[must_use]
    pub fn ty(&self) -> &FieldType {
        let ty = self.field.as_ref().filter(|_| self.path.is_empty());
        ty.and_then(Field::ty).unwrap_or(&FieldType::Json)
    }

    /// The type of one item, when the field is a list.
    #[must_use]
    pub fn item_type(&self) -> &FieldType {
        match self.ty() {
            FieldType::List(item) => item,
            _ => &FieldType::Json,
        }
    }
}

/// A test with its values.
///
/// Values are JSON. The type of the field says what a text means, for example a date. The framework has checked that a value has the form
/// of its type for dates, times, UUIDs and decimals. A new test is a compile error in each store that does not know it.
#[derive(Debug, Clone, PartialEq)]
pub enum Test {
    /// Equal.
    Eq(Value),
    /// Not equal.
    Ne(Value),
    /// Greater.
    Gt(Value),
    /// Greater or equal.
    Gte(Value),
    /// Less.
    Lt(Value),
    /// Less or equal.
    Lte(Value),
    /// Between two values, with both of them.
    Between(Value, Value),
    /// One of these values. The list can be empty: then no record matches.
    In(Vec<Value>),
    /// None of these values. The list can be empty: then every record matches.
    NotIn(Vec<Value>),
    /// Null or not there.
    IsNull,
    /// Has a value.
    IsNotNull,
    /// Is there. It can be null.
    Exists,
    /// The list in the field has this item.
    Contains(Value),
    /// The list in the field has one of these items.
    ContainsAny(Vec<Value>),
    /// The list in the field has all these items.
    ContainsAll(Vec<Value>),
    /// The text starts like this. A sign like `%` or `*` has no special meaning.
    StartsWith(String),
    /// The text ends like this.
    EndsWith(String),
    /// The text has this in it.
    ContainsText(String),
    /// An operator of one store. A store refuses a name that it does not know.
    Provider {
        /// The whole name.
        operator: String,
        /// Its value.
        value: ProviderValue,
    },
}

/// The value of an operator of one store.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ProviderValue {
    /// A value. Null when the program gave none.
    Json(Value),
    /// A condition for the values inside of the field.
    Condition(Box<Condition>),
}

impl Test {
    /// The name of the operator, for a message.
    #[must_use]
    pub fn operator(&self) -> &str {
        match self {
            Self::Eq(_) => "eq",
            Self::Ne(_) => "ne",
            Self::Gt(_) => "gt",
            Self::Gte(_) => "gte",
            Self::Lt(_) => "lt",
            Self::Lte(_) => "lte",
            Self::Between(..) => "between",
            Self::In(_) => "in",
            Self::NotIn(_) => "not_in",
            Self::IsNull => "is_null",
            Self::IsNotNull => "is_not_null",
            Self::Exists => "exists",
            Self::Contains(_) => "contains",
            Self::ContainsAny(_) => "contains_any",
            Self::ContainsAll(_) => "contains_all",
            Self::StartsWith(_) => "starts_with",
            Self::EndsWith(_) => "ends_with",
            Self::ContainsText(_) => "contains_text",
            Self::Provider { operator, .. } => operator,
        }
    }

    /// The error of a store that cannot do this test.
    #[must_use]
    pub fn unsupported(&self, store: &str) -> Error {
        Error::new(
            ErrorKind::Unsupported,
            format!(
                "Filter operator '{}' is not supported by {store}.",
                self.operator()
            ),
        )
    }
}

/// Checks a filter and makes the form for a store.
pub(crate) fn to_condition(filter: &Filter, definition: &Definition) -> Result<Condition> {
    check(filter, Some(definition), false)?;
    convert(filter, Some(definition))
}

fn convert(filter: &Filter, definition: Option<&Definition>) -> Result<Condition> {
    let group = |parts: &[Filter]| {
        let parts = parts.iter().map(|part| convert(part, definition));
        parts.collect::<Result<Vec<_>>>()
    };
    let (name, operator, value) = match filter {
        Filter::And(parts) => return Ok(Condition::And(group(parts)?)),
        Filter::Or(parts) => return Ok(Condition::Or(group(parts)?)),
        Filter::Not(part) => return Ok(Condition::Not(Box::new(convert(part, definition)?))),
        Filter::Field {
            field,
            operator,
            value,
        } => (field, operator, value),
    };
    let mut parts = name.split('.');
    let first = parts.next().unwrap_or(name);
    let path: Vec<_> = parts.map(str::to_owned).collect();
    let field = definition
        .and_then(|definition| definition.field(first))
        .cloned();
    let condition = FieldCondition {
        test: to_test(operator, value)?,
        name: name.clone(),
        field,
        path,
    };
    check_types(&condition)?;
    Ok(Condition::Field(Box::new(condition)))
}

fn to_test(operator: &Operator, value: &FilterValue) -> Result<Test> {
    let json = match value {
        FilterValue::Json(value) => value.clone(),
        _ => Value::Null,
    };
    let list = |value: Value| match value {
        Value::Array(items) => items,
        _ => Vec::new(),
    };
    let text = |value: Value| match value {
        Value::String(text) => text,
        _ => String::new(),
    };
    Ok(match operator {
        Operator::Eq => Test::Eq(json),
        Operator::Ne => Test::Ne(json),
        Operator::Gt => Test::Gt(json),
        Operator::Gte => Test::Gte(json),
        Operator::Lt => Test::Lt(json),
        Operator::Lte => Test::Lte(json),
        Operator::Between => {
            let mut limits = list(json).into_iter();
            let mut next = || limits.next().unwrap_or_default();
            Test::Between(next(), next())
        }
        Operator::In => Test::In(list(json)),
        Operator::NotIn => Test::NotIn(list(json)),
        Operator::IsNull => Test::IsNull,
        Operator::IsNotNull => Test::IsNotNull,
        Operator::Exists => Test::Exists,
        Operator::Contains => Test::Contains(json),
        Operator::ContainsAny => Test::ContainsAny(list(json)),
        Operator::ContainsAll => Test::ContainsAll(list(json)),
        Operator::StartsWith => Test::StartsWith(text(json)),
        Operator::EndsWith => Test::EndsWith(text(json)),
        Operator::ContainsText => Test::ContainsText(text(json)),
        Operator::Provider(operator) => Test::Provider {
            operator: operator.clone(),
            value: match value {
                FilterValue::Filter(filter) => {
                    ProviderValue::Condition(Box::new(convert(filter, None)?))
                }
                _ => ProviderValue::Json(json),
            },
        },
    })
}

/// A date that is not a date would silently match nothing, or fail far away in the database.
fn check_types(condition: &FieldCondition) -> Result<()> {
    let ty = condition.ty();
    let (values, ty): (Vec<&Value>, _) = match &condition.test {
        Test::Eq(value)
        | Test::Ne(value)
        | Test::Gt(value)
        | Test::Gte(value)
        | Test::Lt(value)
        | Test::Lte(value) => (vec![value], ty),
        Test::Between(from, to) => (vec![from, to], ty),
        Test::In(values) | Test::NotIn(values) => (values.iter().collect(), ty),
        Test::Contains(value) => (vec![value], condition.item_type()),
        Test::ContainsAny(values) | Test::ContainsAll(values) => {
            (values.iter().collect(), condition.item_type())
        }
        _ => return Ok(()),
    };
    for value in values {
        if Scalar::read(value, ty).is_none() {
            return Err(Error::new(
                ErrorKind::InvalidType,
                format!(
                    "Filter cannot compare field '{}' of type '{ty}' with this value.",
                    condition.name
                ),
            ));
        }
    }
    Ok(())
}
