//! A statement: its text, and its values apart from the text.

use std::fmt;

use agent_framework_types::{Error, ErrorKind, Result};

use crate::dialect::{Dialect, Slot};
use crate::value::SqlValue;

/// A statement with its values. The first placeholder is for the first value.
#[derive(Clone, PartialEq, Default)]
pub struct Statement {
    /// The text. It has a placeholder where a value goes.
    pub text: String,
    /// The values.
    pub values: Vec<SqlValue>,
}

impl Statement {
    /// A statement without values.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            values: Vec::new(),
        }
    }

    /// Adds the value for the next placeholder.
    #[must_use]
    pub fn value(mut self, value: impl Into<SqlValue>) -> Self {
        self.values.push(value.into());
        self
    }
}

/// The values can be data of a person, so a log sees only their number.
impl fmt::Debug for Statement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Statement")
            .field("text", &self.text)
            .field("values", &self.values.len())
            .finish()
    }
}

/// Collects the values while somebody writes the text.
pub struct Writer<'d> {
    pub(crate) dialect: &'d dyn Dialect,
    values: Vec<SqlValue>,
}

impl<'d> Writer<'d> {
    /// A writer without values.
    #[must_use]
    pub fn new(dialect: &'d dyn Dialect) -> Self {
        Self {
            dialect,
            values: Vec::new(),
        }
    }

    /// Takes a value and gives the placeholder for the text. The text can have the placeholder more than once.
    ///
    /// # Errors
    ///
    /// The database does not take so many values.
    pub fn bind(&mut self, value: SqlValue, slot: Slot<'_>) -> Result<String> {
        let most = self.dialect.max_parameters();
        if self.values.len() >= most {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!(
                    "{} queries support at most {most} bound parameters.",
                    self.dialect.name()
                ),
            ));
        }
        self.values.push(value);
        Ok(self.dialect.placeholder(self.values.len(), slot))
    }

    /// The statement with this text and all values.
    #[must_use]
    pub fn finish(self, text: String) -> Statement {
        Statement {
            text,
            values: self.values,
        }
    }
}
