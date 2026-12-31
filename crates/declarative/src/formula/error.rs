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

/// The numbers of `ErrorKind` in `PowerFx` that this crate uses itself.
pub(super) mod code {
    pub(crate) const DIVISION: i64 = 13;
    pub(crate) const NUMERIC: i64 = 24;
    pub(crate) const ARGUMENT: i64 = 25;
    pub(crate) const NOT_APPLICABLE: i64 = 27;
    pub(crate) const CUSTOM: i64 = 1000;
}

/// One error for `FirstError` and `AllErrors`.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Report {
    /// The number of its `ErrorKind`.
    pub code: i64,
    pub message: String,
    /// The function `Error` made the message of a value. Only the formula itself can read it.
    pub is_private: bool,
}

impl Report {
    fn shown(&self) -> &str {
        if self.is_private {
            "The formula made this error, with a text that can have private data"
        } else {
            &self.message
        }
    }
}

impl fmt::Debug for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Report")
            .field("code", &self.code)
            .field("message", &self.shown())
            .finish_non_exhaustive()
    }
}

/// An error in a formula with its place. It never shows a value, because a value can be a secret. The function `Error` shows its text only
/// when the author wrote it in the formula: `Error("No stock")`, and not `Error(Local.answer)`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub struct FormulaError(Box<Details>);

/// They have a box, because each level of a deep formula keeps a place for an error on the stack.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Details {
    kind: FormulaErrorKind,
    first: Report,
    /// `Error` can give more than one.
    others: Vec<Report>,
    at: usize,
    place: (usize, usize),
}

impl FormulaError {
    /// `at` is a byte of the formula. [`Self::placed`] makes a line and a column of it.
    pub(super) fn new(kind: FormulaErrorKind, at: usize, message: impl Into<String>) -> Self {
        Self(Box::new(Details {
            kind,
            first: Report {
                code: code::ARGUMENT,
                message: message.into(),
                is_private: false,
            },
            others: Vec::new(),
            at,
            place: (1, 1),
        }))
    }

    pub(super) fn syntax(at: usize, message: impl Into<String>) -> Self {
        Self::new(FormulaErrorKind::Syntax, at, message)
    }

    pub(super) fn value(at: usize, message: impl Into<String>) -> Self {
        Self::new(FormulaErrorKind::Value, at, message)
    }

    /// An error value with another number of `ErrorKind`.
    pub(super) fn coded(at: usize, code: i64, message: impl Into<String>) -> Self {
        let mut error = Self::value(at, message);
        error.0.first.code = code;
        error
    }

    pub(super) fn division(at: usize) -> Self {
        Self::coded(at, code::DIVISION, "The formula divides by zero")
    }

    /// The errors of the function `Error`.
    pub(super) fn custom(at: usize, first: Report, others: Vec<Report>) -> Self {
        let mut error = Self::value(at, "");
        error.0.first = first;
        error.0.others = others;
        error
    }

    pub(super) fn reports(&self) -> impl Iterator<Item = &Report> {
        std::iter::once(&self.0.first).chain(&self.0.others)
    }

    /// A formula with more characters than this.
    pub(crate) fn too_long(most: usize) -> Self {
        let text = format!("The formula has more than {most} characters");
        Self::new(FormulaErrorKind::Limit, 0, text)
    }

    pub(super) fn placed(mut self, formula: &str) -> Self {
        let before = formula.get(..self.0.at).unwrap_or(formula);
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or(before).chars().count() + 1;
        self.0.place = (line, column);
        self
    }

    /// The reason.
    #[must_use]
    pub fn kind(&self) -> FormulaErrorKind {
        self.0.kind
    }

    /// The line, from 1.
    #[must_use]
    pub fn line(&self) -> usize {
        self.0.place.0
    }

    /// The column, from 1.
    #[must_use]
    pub fn column(&self) -> usize {
        self.0.place.1
    }
}

impl fmt::Display for FormulaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (line, column) = self.0.place;
        write!(f, "{} (line {line}, column {column})", self.0.first.shown())
    }
}

impl From<FormulaError> for Error {
    fn from(error: FormulaError) -> Self {
        let kind = match error.kind() {
            FormulaErrorKind::Function => ErrorKind::Unsupported,
            _ => ErrorKind::InvalidValue,
        };
        Self::new(kind, format!("The formula failed: {error}")).with_source(error)
    }
}
