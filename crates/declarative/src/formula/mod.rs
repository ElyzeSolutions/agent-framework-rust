//! The language of formulas, a part of `PowerFx`.
//!
//! A [`Formula`] is checked when it is made: a function that does not exist here is an error with its place, also when the formula would
//! never call it. A formula only reads the names that the program gives. It cannot change them, read a file or call a service, and its
//! work has a limit.

mod clock;
mod convert;
mod error;
mod eval;
mod format;
mod functions;
mod lexer;
mod limits;
mod options;
mod parser;
mod syntax;

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

pub use clock::FormulaClock;
pub use error::{FormulaError, FormulaErrorKind};
pub(crate) use functions::text_of_message;
pub use limits::FormulaLimits;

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
        Self::parse_within(text, FormulaLimits::default())
    }

    /// The same with own limits.
    ///
    /// # Errors
    ///
    /// As for [`Self::parse`].
    pub fn parse_within(text: &str, limits: FormulaLimits) -> Result<Self, FormulaError> {
        Ok(Self {
            text: text.into(),
            root: Arc::new(parser::parse(text, limits)?),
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
        self.run(names, false, FormulaClock::system())
    }

    /// As [`Self::evaluate`], with another clock or time zone.
    ///
    /// # Errors
    ///
    /// As for [`Self::evaluate`].
    pub fn evaluate_with(
        &self,
        names: &Record,
        clock: &FormulaClock,
    ) -> Result<Value, FormulaError> {
        self.run(names, false, clock)
    }

    /// The value of the formula. A name or a field that is not there is blank.
    ///
    /// # Errors
    ///
    /// A value has a wrong kind, or the formula needs too much work.
    pub fn evaluate_or_blank(&self, names: &Record) -> Result<Value, FormulaError> {
        self.run(names, true, FormulaClock::system())
    }

    /// The same for names that are not in one record.
    pub(crate) fn evaluate_in(
        &self,
        names: &dyn Names,
        clock: &FormulaClock,
    ) -> Result<Value, FormulaError> {
        self.run(names, true, clock)
    }

    fn run(
        &self,
        names: &dyn Names,
        is_lenient: bool,
        clock: &FormulaClock,
    ) -> Result<Value, FormulaError> {
        eval::evaluate(&self.root, names, is_lenient, clock)
            .map_err(|error| error.placed(&self.text))
    }

    /// True when the formula has this name.
    pub(crate) fn reads(&self, name: &str) -> bool {
        let mut is_read = false;
        walk(&self.root, &mut |expr| {
            is_read |= matches!(&expr.kind, ExprKind::Name(known) if known == name);
        });
        is_read
    }

    /// Adds the fields that the formula reads from this name: `A` and `B` in `Env.A & Env.B` for `Env`.
    pub(crate) fn add_fields_of(&self, name: &str, found: &mut BTreeSet<String>) {
        walk(&self.root, &mut |expr| {
            if let ExprKind::Field(target, field) = &expr.kind
                && matches!(&target.kind, ExprKind::Name(known) if known == name)
            {
                found.insert(field.clone());
            }
        });
    }
}

/// The names that a formula sees.
pub(crate) trait Names {
    /// The value of a name.
    fn find(&self, name: &str) -> Option<&Value>;
}

impl Names for Record {
    fn find(&self, name: &str) -> Option<&Value> {
        self.get(name)
    }
}

fn walk(expr: &Expr, visit: &mut dyn FnMut(&Expr)) {
    visit(expr);
    match &expr.kind {
        ExprKind::Literal(_) | ExprKind::Name(_) | ExprKind::QuotedName(_) => {}
        ExprKind::Field(inner, _)
        | ExprKind::Not(inner)
        | ExprKind::Negative(inner)
        | ExprKind::Percent(inner) => walk(inner, visit),
        ExprKind::Chain(first, rest) => {
            walk(first, visit);
            for (_, expr) in rest {
                walk(expr, visit);
            }
        }
        ExprKind::Call(_, items) | ExprKind::Table(items) | ExprKind::Template(items) => {
            for expr in items {
                walk(expr, visit);
            }
        }
        ExprKind::Record(fields) => {
            for (_, expr) in fields {
                walk(expr, visit);
            }
        }
    }
}

impl fmt::Debug for Formula {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Formula").field(&self.text).finish()
    }
}
