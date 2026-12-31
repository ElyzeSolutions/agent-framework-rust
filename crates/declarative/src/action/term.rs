//! A value of a definition whose formulas are read already.

use std::collections::BTreeMap;

use agent_framework_core::types::Result;

use crate::formula::{Formula, FormulaError, FormulaLimits};
use crate::state::{WorkflowState, check_template};
use crate::value::{Record, Value};

/// A field of an action. A text that starts with `=` is a formula, also inside of a record or a table.
#[derive(Clone, Debug)]
pub(crate) enum Term {
    Fixed(Value),
    Formula(Formula),
    /// A formula that cannot be read. It is an error when the workflow needs the value.
    Broken(FormulaError),
    Record(Vec<(String, Term)>),
    Table(Vec<Term>),
}

impl Term {
    pub(crate) fn read(value: &Value, limits: FormulaLimits) -> Self {
        match value {
            Value::Text(text) => match text.strip_prefix('=') {
                Some(formula) => Self::parse(formula, limits),
                None => Self::Fixed(value.clone()),
            },
            Value::Record(record) => {
                let fields = record.iter();
                let fields =
                    fields.map(|(name, value)| (name.to_owned(), Self::read(value, limits)));
                Self::Record(fields.collect())
            }
            Value::Table(rows) => {
                Self::Table(rows.iter().map(|row| Self::read(row, limits)).collect())
            }
            value => Self::Fixed(value.clone()),
        }
    }

    /// A formula without its `=`.
    pub(crate) fn parse(formula: &str, limits: FormulaLimits) -> Self {
        Formula::parse_within(formula, limits).map_or_else(Self::Broken, Self::Formula)
    }

    /// Which entries of the program the value can name: one, or all when only a run knows it.
    pub(crate) fn choices<'a, T>(&self, all: &'a BTreeMap<String, T>) -> Vec<&'a T> {
        match self {
            Self::Fixed(value) => all.get(&*value.to_text()).into_iter().collect(),
            _ => all.values().collect(),
        }
    }

    /// The first formula that cannot be read.
    pub(crate) fn broken(&self) -> Option<&FormulaError> {
        match self {
            Self::Broken(error) => Some(error),
            Self::Record(fields) => fields.iter().find_map(|(_, term)| term.broken()),
            Self::Table(rows) => rows.iter().find_map(Self::broken),
            Self::Fixed(_) | Self::Formula(_) => None,
        }
    }

    /// The value now.
    pub(crate) fn value(&self, state: &WorkflowState) -> Result<Value> {
        Ok(match self {
            Self::Fixed(value) => value.clone(),
            Self::Formula(formula) => state.eval_formula(formula)?,
            Self::Broken(error) => return Err(error.clone().into()),
            Self::Record(fields) => {
                let mut record = Record::new();
                for (name, term) in fields {
                    record.insert(name.as_str(), term.value(state)?);
                }
                record.into()
            }
            Self::Table(rows) => {
                let rows = rows.iter().map(|row| row.value(state));
                Value::Table(rows.collect::<Result<_>>()?)
            }
        })
    }

    /// The text now. Nothing is empty.
    pub(crate) fn text(&self, state: &WorkflowState) -> Result<String> {
        Ok(self.value(state)?.to_text().into_owned())
    }
}

/// A text for a person: a formula, or a text with `{Local.name}` in it.
#[derive(Clone, Debug)]
pub(crate) enum Prose {
    Term(Term),
    Template(String),
}

impl Prose {
    /// Reads a text, or the `text` of a record around it.
    pub(crate) fn read(value: &Value, limits: FormulaLimits) -> Self {
        let value = value.get("text").unwrap_or(value);
        let template = match value {
            Value::Text(text) if !text.starts_with('=') => text.clone(),
            Value::Record(record) => unquoted(record).unwrap_or_default(),
            value => return Self::Term(Term::read(value, limits)),
        };
        match check_template(&template, limits) {
            Ok(()) => Self::Template(template),
            Err(error) => Self::Term(Term::Broken(error)),
        }
    }

    /// The text now.
    pub(crate) fn text(&self, state: &WorkflowState) -> Result<String> {
        match self {
            Self::Term(term) => term.text(state),
            Self::Template(text) => state.interpolate(text),
        }
    }
}

/// YAML reads `text: {Local.name}` without quotation marks as a map with one name and no value.
fn unquoted(record: &Record) -> Option<String> {
    let mut fields = record.iter();
    match (fields.next()?, fields.next()) {
        ((name, Value::Blank), None) => Some(format!("{{{name}}}")),
        _ => None,
    }
}
