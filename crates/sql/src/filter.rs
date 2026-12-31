//! A condition as text and parameters.
//!
//! Each part of the text is true or false and never null. So `NOT`, `AND` and `OR` need no care, and a null in a record never hides it:
//! a comparison starts with `column IS NOT NULL AND`, which is false for a null, and its `NOT` is true.

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::{Condition, FieldCondition, Test};
use agent_framework_vectors::{Field, FieldType};
use serde_json::Value;

use crate::dialect::{Comparison, Dialect, Slot};
use crate::encode::encode;
use crate::number::{Exact, for_floats, for_integers};
use crate::statement::{Statement, Writer};
use crate::value::SqlValue;

/// The text of a condition with its values, as it is after `WHERE`. The table has the name `t`.
///
/// # Errors
///
/// The store cannot ask this, or a value does not fit its field.
pub fn translate(dialect: &dyn Dialect, condition: &Condition) -> Result<Statement> {
    let mut writer = Writer::new(dialect);
    let text = writer.condition(condition)?;
    Ok(writer.finish(text))
}

/// A field that a filter or an order can use.
pub(crate) fn plain_field<'a>(
    store: &str,
    field: Option<&'a Field>,
    is_nested: bool,
) -> Result<(&'a Field, &'a FieldType)> {
    let refused = |text: String| Error::new(ErrorKind::Unsupported, text);
    let field = field.filter(|_| !is_nested).ok_or_else(|| {
        refused(format!(
            "{store} filters and ordering do not support nested field paths."
        ))
    })?;
    let ty = field.ty().ok_or_else(|| {
        refused("Filtering and ordering vector columns is not supported.".to_owned())
    })?;
    Ok((field, ty))
}

impl Writer<'_> {
    pub(crate) fn condition(&mut self, condition: &Condition) -> Result<String> {
        match condition {
            Condition::Field(condition) => self.test(condition),
            Condition::And(parts) => self.group(parts, " AND "),
            Condition::Or(parts) => self.group(parts, " OR "),
            Condition::Not(part) => Ok(format!("(NOT ({}))", self.condition(part)?)),
        }
    }

    fn group(&mut self, parts: &[Condition], between: &str) -> Result<String> {
        let parts = parts.iter().map(|part| self.condition(part));
        let parts = parts.collect::<Result<Vec<_>>>()?;
        Ok(format!("({})", parts.join(between)))
    }

    fn test(&mut self, condition: &FieldCondition) -> Result<String> {
        let dialect = self.dialect;
        let (field, ty) = plain_field(
            dialect.name(),
            condition.field.as_ref(),
            !condition.path.is_empty(),
        )?;
        let column = format!("t.{}", dialect.quote(field.storage_name())?);
        let column = dialect.comparable(field, &column);
        let target = Target {
            field,
            ty,
            column: &column,
            condition,
        };
        let there = format!("{column} IS NOT NULL");
        Ok(match &condition.test {
            Test::Exists => dialect.truth(true).to_owned(),
            Test::IsNull => format!("{column} IS NULL"),
            Test::IsNotNull => there,
            Test::Eq(value) => self.equality(&target, value)?,
            Test::Ne(value) => format!("(NOT ({}))", self.equality(&target, value)?),
            Test::In(values) => format!("({there} AND {})", self.any_equal(&target, values)?),
            Test::NotIn(values) => {
                format!("({there} AND (NOT {}))", self.any_equal(&target, values)?)
            }
            Test::Gt(value) => self.order(&target, Comparison::Greater, value)?,
            Test::Gte(value) => self.order(&target, Comparison::GreaterOrEqual, value)?,
            Test::Lt(value) => self.order(&target, Comparison::Less, value)?,
            Test::Lte(value) => self.order(&target, Comparison::LessOrEqual, value)?,
            Test::Between(from, to) => {
                let from = self.order(&target, Comparison::GreaterOrEqual, from)?;
                let to = self.order(&target, Comparison::LessOrEqual, to)?;
                format!("({from} AND {to})")
            }
            Test::StartsWith(text) => self.pattern(&target, "", text, "%")?,
            Test::EndsWith(text) => self.pattern(&target, "%", text, "")?,
            Test::ContainsText(text) => self.pattern(&target, "%", text, "%")?,
            Test::Contains(value) => {
                let values = std::slice::from_ref(value);
                self.items(&target, values, " OR ", false)?
            }
            Test::ContainsAny(values) => self.items(&target, values, " OR ", false)?,
            Test::ContainsAll(values) => self.items(&target, values, " AND ", true)?,
            Test::Provider { .. } => return Err(condition.test.unsupported(dialect.name())),
        })
    }

    /// The parts joined, or what an empty list means.
    fn join(&self, parts: &[String], between: &str, when_empty: bool) -> String {
        if parts.is_empty() {
            return format!("({})", self.dialect.truth(when_empty));
        }
        format!("({})", parts.join(between))
    }

    fn any_equal(&mut self, target: &Target<'_>, values: &[Value]) -> Result<String> {
        let parts = values.iter().map(|value| self.equality(target, value));
        let parts = parts.collect::<Result<Vec<_>>>()?;
        Ok(self.join(&parts, " OR ", false))
    }

    fn equality(&mut self, target: &Target<'_>, value: &Value) -> Result<String> {
        let dialect = self.dialect;
        if !dialect.has_equality(target.ty) {
            return Err(target.condition.test.unsupported(dialect.name()));
        }
        if value.is_null() {
            return Ok(format!("{} IS NULL", target.column));
        }
        if let Some(text) = self.number(target, Comparison::Equal, value)? {
            return Ok(text);
        }
        match encode(dialect, target.field, value) {
            Ok(value) => self.compare(target, Comparison::Equal, value),
            // The text `1` and the number 1 are different, so no record can be equal.
            Err(error) if error.kind() == ErrorKind::InvalidType => {
                Ok(dialect.truth(false).to_owned())
            }
            Err(error) => Err(error),
        }
    }

    fn order(&mut self, target: &Target<'_>, how: Comparison, value: &Value) -> Result<String> {
        let dialect = self.dialect;
        if !dialect.has_order(target.ty) {
            let text = format!(
                "Ordered {} filtering is not supported for '{}'.",
                dialect.name(),
                target.ty
            );
            return Err(Error::new(ErrorKind::Unsupported, text));
        }
        if value.is_null() || value.is_boolean() {
            return Err(Error::new(
                ErrorKind::InvalidType,
                "Ordered filter operands must be non-null scalars of the column's type.",
            ));
        }
        if let Some(text) = self.number(target, how, value)? {
            return Ok(text);
        }
        let value = encode(dialect, target.field, value)?;
        self.compare(target, how, value)
    }

    /// Compares a column of numbers with a number. `None`: one of them is something else.
    fn number(
        &mut self,
        target: &Target<'_>,
        how: Comparison,
        value: &Value,
    ) -> Result<Option<String>> {
        let Value::Number(number) = value else {
            return Ok(None);
        };
        let exact = match target.ty {
            FieldType::Integer => {
                self.dialect.check_number(target.field, how, number)?;
                match for_integers(how, number) {
                    Exact::Test(how, number) => Exact::Test(how, SqlValue::Integer(number)),
                    Exact::Always => Exact::Always,
                    Exact::Never => Exact::Never,
                }
            }
            FieldType::Float => {
                self.dialect.check_number(target.field, how, number)?;
                match for_floats(how, number) {
                    Exact::Test(how, number) => Exact::Test(how, SqlValue::Float(number)),
                    Exact::Always => Exact::Always,
                    Exact::Never => Exact::Never,
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(match exact {
            Exact::Test(how, value) => self.compare(target, how, value)?,
            Exact::Always => format!("{} IS NOT NULL", target.column),
            Exact::Never => self.dialect.truth(false).to_owned(),
        }))
    }

    fn compare(&mut self, target: &Target<'_>, how: Comparison, value: SqlValue) -> Result<String> {
        let parameter = self.bind(value, Slot::Field(target.field))?;
        let column = target.column;
        let test = self.dialect.compare(target.ty, column, how, &parameter);
        Ok(format!("({column} IS NOT NULL AND {test})"))
    }

    fn pattern(
        &mut self,
        target: &Target<'_>,
        before: &str,
        text: &str,
        after: &str,
    ) -> Result<String> {
        if *target.ty != FieldType::Text {
            return Err(Error::new(
                ErrorKind::InvalidType,
                format!(
                    "Text filtering requires a text column, not '{}'.",
                    target.ty
                ),
            ));
        }
        let pattern = format!("{before}{}{after}", self.dialect.escape_pattern(text));
        self.dialect.check_pattern(&pattern)?;
        let parameter = self.bind(SqlValue::Text(pattern), Slot::Text)?;
        let column = target.column;
        Ok(format!(
            "({column} IS NOT NULL AND {column} LIKE {parameter} ESCAPE '!')"
        ))
    }

    fn items(
        &mut self,
        target: &Target<'_>,
        values: &[Value],
        between: &str,
        when_empty: bool,
    ) -> Result<String> {
        let column = target.column;
        let unsupported = || target.condition.test.unsupported(self.dialect.name());
        if self.dialect.has_item(column, "").is_none() {
            return Err(unsupported());
        }
        match target.ty {
            // Two texts can be the same time or the same number here, and JSON does not know it.
            FieldType::List(item) if !compares_as_json(item) => return Err(unsupported()),
            FieldType::List(_) | FieldType::Json => {}
            _ => {
                return Err(Error::new(
                    ErrorKind::InvalidType,
                    "Collection membership requires a list column.",
                ));
            }
        }
        let mut parts = Vec::with_capacity(values.len());
        for value in values {
            let value = self
                .dialect
                .adapt(target.field, SqlValue::Json(value.clone()))?;
            let parameter = self.bind(value, Slot::Json)?;
            parts.extend(self.dialect.has_item(column, &parameter));
        }
        let parts = self.join(&parts, between, when_empty);
        Ok(format!("({column} IS NOT NULL AND {parts})"))
    }
}

struct Target<'a> {
    field: &'a Field,
    ty: &'a FieldType,
    column: &'a str,
    condition: &'a FieldCondition,
}

fn compares_as_json(item: &FieldType) -> bool {
    match item {
        FieldType::List(item) => compares_as_json(item),
        FieldType::Json
        | FieldType::Text
        | FieldType::Integer
        | FieldType::Float
        | FieldType::Bool
        | FieldType::Bytes => true,
        _ => false,
    }
}
