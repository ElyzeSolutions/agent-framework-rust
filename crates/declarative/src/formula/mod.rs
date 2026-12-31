//! The language of formulas, a part of `PowerFx`.
//!
//! A [`Formula`] is checked when it is made: a function that does not exist here is an error with its place, also when the formula would
//! never call it. A formula only reads the names that the program gives. It cannot change them, read a file or call a service, and its
//! work has a limit.

mod convert;
mod error;
mod eval;
mod functions;
mod lexer;
mod parser;
mod syntax;

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

pub use error::{FormulaError, FormulaErrorKind};
#[expect(unused_imports, reason = "the state of a workflow will use it")]
pub(crate) use functions::text_of_message;

use crate::value::{Record, Value};
use syntax::{Expr, ExprKind};

/// A formula that is ready to run. A clone is cheap.
#[derive(Clone)]
pub struct Formula {
    text: Arc<str>,
    root: Arc<Expr>,
}

impl Formula {
    /// Reads a formula without the `=` in front of it.
    ///
    /// # Errors
    ///
    /// The text is no formula, it calls a function that is not supported, or it is too long or too deep.
    pub fn parse(text: &str) -> Result<Self, FormulaError> {
        Ok(Self {
            text: text.into(),
            root: Arc::new(parser::parse(text)?),
        })
    }

    /// Reads a text of a definition. None: it does not start with `=`, so it is a plain text.
    ///
    /// # Errors
    ///
    /// As for [`Self::parse`].
    pub fn of(text: &str) -> Option<Result<Self, FormulaError>> {
        text.strip_prefix('=').map(Self::parse)
    }

    /// The text of the author, without the `=`.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The value of the formula. A name or a field that is not there is an error.
    ///
    /// # Errors
    ///
    /// A name is not there, a value has a wrong kind, or the formula needs too much work.
    pub fn evaluate(&self, names: &Record) -> Result<Value, FormulaError> {
        self.run(names, false)
    }

    /// The value of the formula. A name or a field that is not there is blank.
    ///
    /// # Errors
    ///
    /// A value has a wrong kind, or the formula needs too much work.
    pub fn evaluate_or_blank(&self, names: &Record) -> Result<Value, FormulaError> {
        self.run(names, true)
    }

    fn run(&self, names: &Record, is_lenient: bool) -> Result<Value, FormulaError> {
        eval::evaluate(&self.root, names, is_lenient).map_err(|error| error.placed(&self.text))
    }

    /// The fields that the formula reads from this name: `A` and `B` in `Env.A & Env.B` for `Env`.
    pub(crate) fn add_fields_of(&self, name: &str, found: &mut BTreeSet<String>) {
        fields_of(&self.root, name, found);
    }
}

fn fields_of(expr: &Expr, name: &str, found: &mut BTreeSet<String>) {
    match &expr.kind {
        ExprKind::Literal(_) | ExprKind::Name(_) | ExprKind::QuotedName(_) => {}
        ExprKind::Field(target, field) => {
            if matches!(&target.kind, ExprKind::Name(known) if known == name) {
                found.insert(field.clone());
            }
            fields_of(target, name, found);
        }
        ExprKind::Not(inner) | ExprKind::Negative(inner) | ExprKind::Percent(inner) => {
            fields_of(inner, name, found);
        }
        ExprKind::Chain(first, rest) => {
            fields_of(first, name, found);
            for (_, expr) in rest {
                fields_of(expr, name, found);
            }
        }
        ExprKind::Call(_, items) | ExprKind::Table(items) | ExprKind::Template(items) => {
            for expr in items {
                fields_of(expr, name, found);
            }
        }
        ExprKind::Record(fields) => {
            for (_, expr) in fields {
                fields_of(expr, name, found);
            }
        }
    }
}

impl fmt::Debug for Formula {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Formula").field(&self.text).finish()
    }
}
