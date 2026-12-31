//! Filters in the language of Redis Search.
//!
//! Each value goes next to the query as a parameter, never into its text. The names in the text have only letters, digits and `_`.

use agent_framework_types::Result;
use agent_framework_vectors::store::{Condition, FieldCondition, Test};
use agent_framework_vectors::{Field, FieldType};
use serde_json::{Number, Value};

use super::record::{indexed_number, is_tag};
use super::schema::is_indexed;
use super::{STORE, unsupported};
use crate::index::Storage;

/// A query with its values.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Query {
    pub(super) text: String,
    pub(super) values: Vec<(String, Vec<u8>)>,
}

impl Query {
    /// The query for a condition, or for all records.
    pub(super) fn new(condition: Option<&Condition>, storage: Storage) -> Result<Self> {
        let mut writer = Writer {
            storage,
            values: Vec::new(),
        };
        let text = match condition {
            Some(condition) => writer.group(condition)?,
            None => "*".to_owned(),
        };
        Ok(Self {
            text,
            values: writer.values,
        })
    }
}

/// What a field can be asked for.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Bool,
    Number,
    List,
}

struct Writer {
    storage: Storage,
    values: Vec<(String, Vec<u8>)>,
}

fn all(parts: &[String]) -> String {
    format!("({})", parts.join(" "))
}

fn any(parts: &[String]) -> String {
    format!("({})", parts.join(" | "))
}

fn not(part: &str) -> String {
    format!("(-({part}))")
}

fn present(name: &str) -> String {
    not(&format!("ismissing(@{name})"))
}

/// Finds nothing.
fn never(name: &str) -> String {
    format!("(ismissing(@{name}) -ismissing(@{name}))")
}

impl Writer {
    fn group(&mut self, condition: &Condition) -> Result<String> {
        let mut parts = |parts: &[Condition]| {
            let parts = parts.iter().map(|part| self.group(part));
            parts.collect::<Result<Vec<_>>>()
        };
        Ok(match condition {
            Condition::And(conditions) => all(&parts(conditions)?),
            Condition::Or(conditions) => any(&parts(conditions)?),
            Condition::Not(condition) => not(&self.group(condition)?),
            Condition::Field(condition) => self.field(condition)?,
        })
    }

    /// Adds a value. The result is its name in the query.
    fn value(&mut self, value: impl Into<Vec<u8>>) -> String {
        let name = format!("p{}", self.values.len());
        let place = format!("${name}");
        self.values.push((name, value.into()));
        place
    }

    fn number(&mut self, value: &Number) -> Result<String> {
        // This form is short for each number, also for the smallest and the biggest one.
        Ok(self.value(format!("{:?}", indexed_number(value)?)))
    }

    fn tag(&mut self, name: &str, text: &str) -> String {
        if text.is_empty() {
            return format!("@{name}:{{\"\"}}");
        }
        if !is_tag(text) {
            // No record can have it.
            return never(name);
        }
        // The server reads a backslash in the value of a parameter as the start of an escape.
        let value = self.value(text.replace('\\', "\\\\"));
        format!("@{name}:{{{value}}}")
    }

    fn equals(&mut self, name: &str, kind: Kind, value: &Value) -> Result<String> {
        Ok(match (kind, value) {
            (Kind::List, _) => {
                return unsupported(
                    "Redis supports string collection membership, not whole-collection equality.",
                );
            }
            (Kind::Number, Value::Number(number)) => {
                let value = self.number(number)?;
                format!("@{name}:[{value} {value}]")
            }
            (Kind::Bool, Value::Bool(value)) => format!("@{name}:{{{value}}}"),
            (Kind::Text, Value::String(text)) => self.tag(name, text),
            _ => never(name),
        })
    }

    fn has_value(&self, name: &str, kind: Kind) -> Result<String> {
        match (self.storage, kind) {
            (Storage::Hash, _) => Ok(present(name)),
            (Storage::Json, Kind::Number) => Ok(format!("@{name}:[-inf +inf]")),
            (Storage::Json, Kind::Bool) => Ok(format!("@{name}:{{true|false}}")),
            (Storage::Json, Kind::Text | Kind::List) => unsupported(
                "Redis JSON TAG indexes cannot distinguish null from all non-null texts and lists; this operator is unsupported.",
            ),
        }
    }

    fn one_of(&mut self, name: &str, kind: Kind, values: &[Value]) -> Result<String> {
        let values = values.iter().filter(|value| !value.is_null());
        let parts = values.map(|value| self.equals(name, kind, value));
        let parts = parts.collect::<Result<Vec<_>>>()?;
        Ok(if parts.is_empty() {
            never(name)
        } else {
            any(&parts)
        })
    }

    fn items(&mut self, name: &str, kind: Kind, items: &[Value]) -> Result<Vec<String>> {
        if kind != Kind::List {
            return unsupported(
                "Redis collection membership requires an indexed list or tuple of strings.",
            );
        }
        let items = items.iter().map(|item| {
            let text = item.as_str();
            text.map_or_else(|| never(name), |text| self.tag(name, text))
        });
        Ok(items.collect())
    }

    /// The numbers between two limits. `None`: there is no limit.
    fn range(
        &mut self,
        name: &str,
        kind: Kind,
        from: Option<(&Value, bool)>,
        to: Option<(&Value, bool)>,
    ) -> Result<String> {
        if kind != Kind::Number {
            return unsupported("Redis ordered comparisons require a numeric indexed field.");
        }
        let mut limit = |limit: Option<(&Value, bool)>, open: &str| -> Result<Option<String>> {
            match limit {
                None => Ok(Some(open.to_owned())),
                Some((Value::Number(number), is_in)) => {
                    let value = self.number(number)?;
                    Ok(Some(if is_in { value } else { format!("({value}") }))
                }
                Some(_) => Ok(None),
            }
        };
        let (from, to) = (limit(from, "-inf")?, limit(to, "+inf")?);
        Ok(match (from, to) {
            (Some(from), Some(to)) => format!("@{name}:[{from} {to}]"),
            _ => never(name),
        })
    }

    fn field(&mut self, condition: &FieldCondition) -> Result<String> {
        let field = condition.field.as_ref().filter(|field| is_indexed(field));
        let Some(field) = field.filter(|_| condition.path.is_empty()) else {
            return unsupported(format!(
                "Redis filters require a declared, indexed, non-vector field; got '{}'.",
                condition.name
            ));
        };
        let (name, kind) = (field.storage_name(), kind_of(field));
        Ok(match &condition.test {
            Test::Exists => present(name),
            Test::IsNotNull => self.has_value(name, kind)?,
            Test::IsNull => all(&[present(name), not(&self.has_value(name, kind)?)]),
            Test::Eq(value) => self.equals(name, kind, value)?,
            Test::Ne(value) => {
                let equals = self.equals(name, kind, value)?;
                all(&[present(name), not(&equals)])
            }
            Test::In(values) => self.one_of(name, kind, values)?,
            Test::NotIn(values) => {
                let has_value = self.has_value(name, kind)?;
                all(&[has_value, not(&self.one_of(name, kind, values)?)])
            }
            Test::Gt(value) => self.range(name, kind, Some((value, false)), None)?,
            Test::Gte(value) => self.range(name, kind, Some((value, true)), None)?,
            Test::Lt(value) => self.range(name, kind, None, Some((value, false)))?,
            Test::Lte(value) => self.range(name, kind, None, Some((value, true)))?,
            Test::Between(from, to) => {
                self.range(name, kind, Some((from, true)), Some((to, true)))?
            }
            Test::Contains(value) => any(&self.items(name, kind, std::slice::from_ref(value))?),
            Test::ContainsAny(values) => {
                let parts = self.items(name, kind, values)?;
                if parts.is_empty() {
                    never(name)
                } else {
                    any(&parts)
                }
            }
            Test::ContainsAll(values) => {
                let parts = self.items(name, kind, values)?;
                if parts.is_empty() {
                    return unsupported(
                        "Redis cannot distinguish null from an empty TAG array for contains_all=[].",
                    );
                }
                all(&parts)
            }
            // The full-text index knows words and not letters.
            test @ (Test::StartsWith(_)
            | Test::EndsWith(_)
            | Test::ContainsText(_)
            | Test::Provider { .. }) => return Err(test.unsupported(STORE)),
        })
    }
}

fn kind_of(field: &Field) -> Kind {
    match field.ty() {
        Some(FieldType::Integer | FieldType::Float) => Kind::Number,
        Some(FieldType::Bool) => Kind::Bool,
        Some(FieldType::List(_)) => Kind::List,
        _ => Kind::Text,
    }
}
