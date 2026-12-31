//! Answers a condition for a record that is in this process.

use std::cmp::Ordering;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use super::{Condition, FieldCondition, Test};
use crate::definition::{Field, FieldType};
use crate::scalar::Scalar;

impl Condition {
    /// The tests of the fields, in order.
    pub(crate) fn tests(&self) -> Vec<&FieldCondition> {
        match self {
            Self::Field(condition) => vec![condition],
            Self::And(parts) | Self::Or(parts) => parts.iter().flat_map(Self::tests).collect(),
            Self::Not(part) => part.tests(),
        }
    }

    /// Refuses what [`Condition::matches`] cannot answer. `who` cannot do it, for the message.
    pub(crate) fn check_local(&self, who: &str) -> Result<()> {
        for condition in self.tests() {
            if matches!(condition.test, Test::Provider { .. }) {
                return Err(condition.test.unsupported(who));
            }
            let is_vector = |field: &Field| field.as_vector().is_some();
            let problem = if !condition.path.is_empty() {
                "nested filter field paths"
            } else if condition.field.as_ref().is_some_and(is_vector) {
                "a filter on a vector field"
            } else {
                continue;
            };
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("{who} does not support {problem}."),
            ));
        }
        Ok(())
    }

    /// True when a record fits. `values` has the storage names.
    ///
    /// A null fits only [`Test::Ne`] and [`Test::IsNull`] and [`Test::Exists`]. The caller has called
    /// [`Condition::check_local`] before.
    pub(crate) fn matches(&self, values: &JsonMap) -> Result<bool> {
        match self {
            Self::Field(condition) => condition.matches(values.get(condition.storage_name())),
            Self::And(parts) => {
                for part in parts {
                    if !part.matches(values)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Self::Or(parts) => {
                for part in parts {
                    if part.matches(values)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Self::Not(part) => part.matches(values).map(|matches| !matches),
        }
    }
}

impl FieldCondition {
    fn matches(&self, actual: Option<&Value>) -> Result<bool> {
        let actual = match (&self.test, actual) {
            (Test::Exists, actual) => return Ok(actual.is_some()),
            (Test::IsNull, actual) => return Ok(actual.is_none_or(Value::is_null)),
            (Test::Ne(_), None | Some(Value::Null)) => return Ok(true),
            (_, None | Some(Value::Null)) => return Ok(false),
            (Test::IsNotNull, _) => return Ok(true),
            (_, Some(actual)) => actual,
        };
        let matches = match &self.test {
            Test::Eq(value) => self.equals(actual, value),
            Test::Ne(value) => !self.equals(actual, value),
            Test::Gt(value) => self.order(actual, value)?.is_gt(),
            Test::Gte(value) => self.order(actual, value)?.is_ge(),
            Test::Lt(value) => self.order(actual, value)?.is_lt(),
            Test::Lte(value) => self.order(actual, value)?.is_le(),
            Test::Between(from, to) => {
                self.order(actual, from)?.is_ge() && self.order(actual, to)?.is_le()
            }
            Test::In(values) => values.iter().any(|value| self.equals(actual, value)),
            Test::NotIn(values) => !values.iter().any(|value| self.equals(actual, value)),
            Test::Contains(value) => self.has_item(actual, value)?,
            Test::ContainsAny(values) => {
                let mut found = false;
                for value in values {
                    found |= self.has_item(actual, value)?;
                }
                found
            }
            Test::ContainsAll(values) => {
                let mut found = true;
                for value in values {
                    found &= self.has_item(actual, value)?;
                }
                found
            }
            Test::StartsWith(text) => self.text(actual)?.starts_with(text.as_str()),
            Test::EndsWith(text) => self.text(actual)?.ends_with(text.as_str()),
            Test::ContainsText(text) => self.text(actual)?.contains(text.as_str()),
            Test::IsNull | Test::IsNotNull | Test::Exists | Test::Provider { .. } => {
                return Err(self.test.unsupported("a filter in this process"));
            }
        };
        Ok(matches)
    }

    /// Null in a list is a value here: the framework allows it.
    fn equals(&self, actual: &Value, expected: &Value) -> bool {
        equals(actual, expected, self.ty())
    }

    fn order(&self, actual: &Value, expected: &Value) -> Result<Ordering> {
        compare(actual, expected, self.ty()).ok_or_else(|| self.cannot_compare())
    }

    fn has_item(&self, actual: &Value, expected: &Value) -> Result<bool> {
        let items = actual.as_array().ok_or_else(|| self.cannot_compare())?;
        let ty = self.item_type();
        Ok(items.iter().any(|item| equals(item, expected, ty)))
    }

    fn text<'a>(&self, actual: &'a Value) -> Result<&'a str> {
        actual.as_str().ok_or_else(|| self.cannot_compare())
    }

    fn cannot_compare(&self) -> Error {
        Error::new(
            ErrorKind::InvalidValue,
            format!(
                "Filter operator '{}' cannot compare field '{}' with this value.",
                self.test.operator(),
                self.name
            ),
        )
    }
}

fn equals(left: &Value, right: &Value, ty: &FieldType) -> bool {
    match (Scalar::read(left, ty), Scalar::read(right, ty)) {
        (Some(left), Some(right)) => left.equals(&right),
        _ => false,
    }
}

fn compare(left: &Value, right: &Value, ty: &FieldType) -> Option<Ordering> {
    Scalar::read(left, ty)?.compare(&Scalar::read(right, ty)?)
}

/// The order of two values of a field that are not null.
pub(crate) fn compare_values(left: &Value, right: &Value, field: &Field) -> Option<Ordering> {
    compare(left, right, field.ty()?)
}
