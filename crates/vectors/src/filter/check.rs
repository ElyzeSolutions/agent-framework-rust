//! The rules for a filter.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use super::{Filter, FilterValue, Operator};
use crate::definition::Definition;

const MAX_DEPTH: usize = 8;
const MAX_NODES: usize = 64;

fn wrong<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, message))
}

fn wrong_type<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidType, message))
}

/// A name of letters, digits and `_`. `is_path`: several names with dots between them.
pub(super) fn check_name(name: &str, kind: &str, is_path: bool) -> Result<()> {
    if name.is_empty() {
        return wrong(format!("{kind} cannot be empty."));
    }
    let is_name = |part: &str| {
        let mut letters = part.chars();
        letters
            .next()
            .is_some_and(|first| first.is_alphabetic() || first == '_')
            && letters.all(|letter| letter.is_alphanumeric() || letter == '_')
            && !(part.starts_with("__") && part.ends_with("__"))
    };
    let valid = if is_path {
        name.split('.').all(is_name)
    } else {
        is_name(name)
    };
    if valid {
        return Ok(());
    }
    wrong(format!("Invalid {} '{name}'.", kind.to_lowercase()))
}

/// Checks a filter before anybody uses it. Without a definition the field names are not known.
pub(crate) fn check(
    filter: &Filter,
    definition: Option<&Definition>,
    allow_params: bool,
) -> Result<()> {
    let mut check = Check {
        definition,
        allow_params,
        nodes: 0,
    };
    check.filter(filter, 1, false)
}

struct Check<'a> {
    definition: Option<&'a Definition>,
    allow_params: bool,
    nodes: usize,
}

impl Check<'_> {
    fn count(&mut self) -> Result<()> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return wrong(format!(
                "Filters cannot contain more than {MAX_NODES} nodes."
            ));
        }
        Ok(())
    }

    /// `relative`: the filter is for the values inside of a field, so its names are not in the definition.
    fn filter(&mut self, filter: &Filter, depth: usize, relative: bool) -> Result<()> {
        if depth > MAX_DEPTH {
            return wrong(format!("Filters cannot exceed a depth of {MAX_DEPTH}."));
        }
        self.count()?;
        match filter {
            Filter::Field {
                field,
                operator,
                value,
            } => {
                check_name(field, "Filter field name", true)?;
                check_operator(operator)?;
                let first = field.split('.').next().unwrap_or(field);
                let known = |definition: &Definition| definition.field(first).is_some();
                if !relative && !self.definition.is_none_or(known) {
                    return wrong(format!(
                        "Filter field '{field}' is not part of the vector store definition."
                    ));
                }
                self.value(value, depth + 1)?;
                check_shape(operator, value)
            }
            Filter::And(parts) | Filter::Or(parts) => {
                if parts.is_empty() {
                    return wrong("FilterGroup requires at least one filter.");
                }
                let mut parts = parts.iter();
                parts.try_for_each(|part| self.filter(part, depth + 1, relative))
            }
            Filter::Not(part) => self.filter(part, depth + 1, relative),
        }
    }

    fn value(&mut self, value: &FilterValue, depth: usize) -> Result<()> {
        match value {
            FilterValue::None => Ok(()),
            FilterValue::Invalid(reason) => wrong(*reason),
            FilterValue::Param(param) if self.allow_params => param.check(),
            FilterValue::Param(_) => wrong("Param references must be resolved before searching."),
            FilterValue::Filter(filter) => self.filter(filter, depth, true),
            FilterValue::Json(value) => self.json(value, depth),
        }
    }

    fn json(&mut self, value: &Value, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return wrong(format!(
                "Filter values cannot exceed a depth of {MAX_DEPTH}."
            ));
        }
        let mut item = |item: &Value| {
            self.count()?;
            self.json(item, depth + 1)
        };
        match value {
            Value::Array(items) => items.iter().try_for_each(&mut item),
            Value::Object(map) => map.values().try_for_each(&mut item),
            _ => Ok(()),
        }
    }
}

/// The value must fit the operator.
fn check_shape(operator: &Operator, value: &FilterValue) -> Result<()> {
    let json = match (operator, value) {
        (Operator::Provider(_), _) => return Ok(()),
        (Operator::IsNull | Operator::IsNotNull | Operator::Exists, FilterValue::None) => {
            return Ok(());
        }
        (Operator::IsNull | Operator::IsNotNull | Operator::Exists, _) => {
            return wrong(format!(
                "Filter operator '{operator}' does not accept a value."
            ));
        }
        (_, FilterValue::None | FilterValue::Json(Value::Null)) => {
            return wrong(format!("Filter operator '{operator}' requires a value."));
        }
        (_, FilterValue::Param(_)) => return Ok(()),
        (_, FilterValue::Json(value)) => value,
        (_, FilterValue::Filter(_) | FilterValue::Invalid(_)) => {
            return wrong_type(format!(
                "Filter operator '{operator}' does not accept a filter as its value."
            ));
        }
    };
    match operator {
        Operator::StartsWith | Operator::EndsWith | Operator::ContainsText if !json.is_string() => {
            wrong_type("Filter value must be a string.")
        }
        Operator::Between
        | Operator::In
        | Operator::NotIn
        | Operator::ContainsAny
        | Operator::ContainsAll => match json.as_array() {
            None => wrong_type(format!(
                "Filter operator '{operator}' requires a sequence value."
            )),
            Some(items) if *operator == Operator::Between && items.len() != 2 => {
                wrong("'between' requires exactly two boundary values.")
            }
            Some(_) => Ok(()),
        },
        _ => Ok(()),
    }
}

fn check_operator(operator: &Operator) -> Result<()> {
    let Operator::Provider(name) = operator else {
        return Ok(());
    };
    let is_part = |part: &str| {
        part.starts_with(|first: char| first.is_ascii_lowercase())
            && part
                .chars()
                .all(|letter| matches!(letter, 'a'..='z' | '0'..='9' | '_'))
    };
    if name.contains('.') && name.split('.').all(is_part) {
        return Ok(());
    }
    wrong(format!(
        "Unknown filter operator '{name}'. Provider-specific operators must use a namespaced name."
    ))
}

/// Puts the values of the model into the filter. `None`: no condition is left.
pub(crate) fn resolve(filter: &Filter, arguments: &JsonMap) -> Result<Option<Filter>> {
    let group = |parts: &[Filter]| -> Result<Option<Vec<Filter>>> {
        let parts = parts.iter().map(|part| resolve(part, arguments));
        let parts: Vec<_> = parts.filter_map(Result::transpose).collect::<Result<_>>()?;
        Ok((!parts.is_empty()).then_some(parts))
    };
    Ok(match filter {
        Filter::Field {
            field,
            operator,
            value: FilterValue::Param(param),
        } => param
            .resolve(arguments)?
            .map(|value| Filter::new(field.as_str(), operator.clone(), value)),
        Filter::Field {
            field,
            operator,
            value: FilterValue::Filter(inner),
        } => resolve(inner, arguments)?
            .map(|inner| Filter::new(field.as_str(), operator.clone(), inner)),
        Filter::Field { .. } => Some(filter.clone()),
        Filter::And(parts) => group(parts)?.map(Filter::And),
        Filter::Or(parts) => group(parts)?.map(Filter::Or),
        Filter::Not(part) => resolve(part, arguments)?.map(|part| !part),
    })
}
