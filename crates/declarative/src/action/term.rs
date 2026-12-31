//! A value of a definition whose formulas are read already.

use agent_framework_core::types::Result;

use crate::formula::Formula;
use crate::state::WorkflowState;
use crate::value::{Record, Value};

/// A field of an action. A text that starts with `=` is a formula, also inside of a record or a table.
#[derive(Clone, Debug)]
pub(crate) enum Term {
    Fixed(Value),
    Formula(Formula),
    Record(Vec<(String, Term)>),
    Table(Vec<Term>),
}

impl Term {
    /// Reads a value. A wrong formula shows here, before the workflow runs.
    pub(crate) fn read(value: &Value) -> Result<Self> {
        Ok(match value {
            Value::Text(text) => match Formula::of(text) {
                Some(formula) => Self::Formula(formula?),
                None => Self::Fixed(value.clone()),
            },
            Value::Record(record) => {
                let fields = record
                    .iter()
                    .map(|(name, value)| Ok((name.to_owned(), Self::read(value)?)));
                Self::Record(fields.collect::<Result<_>>()?)
            }
            Value::Table(rows) => Self::Table(rows.iter().map(Self::read).collect::<Result<_>>()?),
            value => Self::Fixed(value.clone()),
        })
    }

    /// The value now.
    pub(crate) fn value(&self, state: &WorkflowState) -> Result<Value> {
        Ok(match self {
            Self::Fixed(value) => value.clone(),
            Self::Formula(formula) => state.eval_formula(formula)?,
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
    pub(crate) fn read(value: &Value) -> Result<Self> {
        let value = value.get("text").unwrap_or(value);
        Ok(match value {
            Value::Text(text) if !text.starts_with('=') => Self::Template(text.clone()),
            Value::Record(_) => Self::Template(String::new()),
            value => Self::Term(Term::read(value)?),
        })
    }

    /// The text now.
    pub(crate) fn text(&self, state: &WorkflowState) -> Result<String> {
        match self {
            Self::Term(term) => term.text(state),
            Self::Template(text) => state.interpolate(text),
        }
    }
}
