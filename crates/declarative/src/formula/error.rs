//! What went wrong in a formula, and where.

use std::fmt;

use agent_framework_core::types::{Error, ErrorKind};

/// Why a formula has no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FormulaErrorKind {
    /// The text is no formula.
    Syntax,
    /// The formula calls a function that does not exist here, or in another way than it allows.
    Function,
    /// A name or a field is not there, and the scope does not allow that.
    Name,
    /// A value has a kind or a content that the operation cannot use.
    Value,
    /// The formula or its work is too large.
    Limit,
}

/// An error in a formula with its place. It never shows a value, because a value can be a secret.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub struct FormulaError {
    kind: FormulaErrorKind,
    message: String,
    at: usize,
    place: (usize, usize),
}

impl FormulaError {
    /// `at` is a byte of the formula. [`Self::placed`] makes a line and a column of it.
    pub(super) fn new(kind: FormulaErrorKind, at: usize, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            at,
            place: (1, 1),
        }
    }

    pub(super) fn syntax(at: usize, message: impl Into<String>) -> Self {
        Self::new(FormulaErrorKind::Syntax, at, message)
    }

    pub(super) fn value(at: usize, message: impl Into<String>) -> Self {
        Self::new(FormulaErrorKind::Value, at, message)
    }

    /// A formula with more characters than this.
    pub(crate) fn too_long(most: usize) -> Self {
        let text = format!("The formula has more than {most} characters");
        Self::new(FormulaErrorKind::Limit, 0, text)
    }

    pub(super) fn placed(mut self, formula: &str) -> Self {
        let before = formula.get(..self.at).unwrap_or(formula);
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or(before).chars().count() + 1;
        self.place = (line, column);
        self
    }

    /// The reason.
    #[must_use]
    pub fn kind(&self) -> FormulaErrorKind {
        self.kind
    }

    /// The line, from 1.
    #[must_use]
    pub fn line(&self) -> usize {
        self.place.0
    }

    /// The column, from 1.
    #[must_use]
    pub fn column(&self) -> usize {
        self.place.1
    }
}

impl fmt::Display for FormulaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (line, column) = self.place;
        write!(f, "{} (line {line}, column {column})", self.message)
    }
}

impl From<FormulaError> for Error {
    fn from(error: FormulaError) -> Self {
        let kind = match error.kind {
            FormulaErrorKind::Function => ErrorKind::Unsupported,
            _ => ErrorKind::InvalidValue,
        };
        Self::new(kind, format!("The formula failed: {error}")).with_source(error)
    }
}
