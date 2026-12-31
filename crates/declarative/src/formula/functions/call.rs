//! What a function sees of its call. An argument is not evaluated before the function asks for it.

use std::borrow::Cow;

use crate::formula::error::FormulaError;
use crate::formula::eval::{Context, Evaluated};
use crate::formula::format::{AMERICAN, Language};
use crate::formula::options;
use crate::formula::syntax::Expr;
use crate::value::{Number, Value};

/// One call of a function.
#[derive(Clone, Copy)]
pub(in crate::formula) struct Call<'v> {
    pub context: Context<'v>,
    pub arguments: &'v [Expr],
    pub at: usize,
}

type Found<T> = Result<T, FormulaError>;

impl<'v> Call<'v> {
    pub(super) fn count(&self) -> usize {
        self.arguments.len()
    }

    /// The parser checked the number of arguments, so a missing one is a mistake of the function.
    pub(super) fn argument(&self, index: usize) -> Found<&'v Expr> {
        self.arguments
            .get(index)
            .ok_or_else(|| self.fail("An argument is missing"))
    }

    pub(super) fn fail(&self, reason: impl Into<String>) -> FormulaError {
        FormulaError::value(self.at, reason)
    }

    pub(super) fn spend(&self, work: usize) -> Found<()> {
        self.context.spend(work, self.at)
    }

    pub(super) fn value(&self, index: usize) -> Evaluated<'v> {
        self.context.eval(self.argument(index)?)
    }

    pub(super) fn owned(&self, index: usize) -> Found<Value> {
        self.context.owned(self.argument(index)?)
    }

    pub(super) fn boolean(&self, index: usize) -> Found<bool> {
        self.context.boolean(self.argument(index)?)
    }

    pub(super) fn number(&self, index: usize) -> Found<Number> {
        self.context.number(self.argument(index)?)
    }

    /// The text of an argument. Its characters count as work, because the function reads them.
    pub(super) fn text(&self, index: usize) -> Found<Cow<'v, str>> {
        let text = self.context.text(self.argument(index)?)?;
        self.spend(text.len())?;
        Ok(text)
    }

    /// A whole number that is not negative. A fraction goes away.
    pub(super) fn size(&self, index: usize) -> Found<usize> {
        let number = self.number(index)?.truncated();
        number
            .and_then(|number| usize::try_from(number).ok())
            .ok_or_else(|| self.fail("The number must not be negative or too large"))
    }

    /// The rows of an argument. Blank is a table without rows.
    pub(super) fn rows(&self, index: usize) -> Found<Cow<'v, [Value]>> {
        self.rows_of(self.value(index)?)
    }

    pub(super) fn rows_of(&self, value: Cow<'v, Value>) -> Found<Cow<'v, [Value]>> {
        match value {
            Cow::Borrowed(Value::Table(rows)) => Ok(Cow::Borrowed(rows)),
            Cow::Owned(Value::Table(rows)) => Ok(Cow::Owned(rows)),
            value if value.is_blank() => Ok(Cow::Borrowed(&[])),
            value => Err(self.fail(format!(
                "There is {}, but a table is necessary",
                value.kind()
            ))),
        }
    }

    /// Runs with one row more.
    pub(super) fn in_row<T>(&self, row: &Value, run: impl FnOnce(Call<'_>) -> T) -> T {
        let (arguments, at) = (self.arguments, self.at);
        self.context.in_row(row, |context| {
            run(Call {
                context,
                arguments,
                at,
            })
        })
    }

    /// Copies a row that belongs to the state.
    pub(super) fn keep(&self, row: Cow<'_, Value>) -> Found<Value> {
        self.context.own(row, self.at)
    }

    /// One of the fixed names of a list. Without an argument it is the usual one.
    pub(super) fn option(
        &self,
        index: usize,
        names: &'static [&'static str],
        usual: &'static str,
    ) -> Found<&'static str> {
        if index >= self.count() {
            return Ok(usual);
        }
        let found = options::find(names, &self.text(index)?);
        found.ok_or_else(|| self.fail(format!("The name is one of: {}", names.join(", "))))
    }

    /// The language of an argument. Without one it is the language of the formulas.
    pub(super) fn language(&self, index: usize) -> Found<Language> {
        if index >= self.count() {
            return Ok(AMERICAN);
        }
        let found = Language::find(&self.text(index)?);
        found.ok_or_else(|| self.fail("The language is not supported"))
    }

    pub(super) fn calculated(&self, number: Option<Number>) -> Evaluated<'v> {
        super::super::eval::result(number, self.at)
    }

    pub(super) fn equal(&self, left: &Value, right: &Value) -> Found<bool> {
        self.context.read(left, self.at)?;
        self.context.equal(left, right, self.at)
    }
}

/// One row of a table, or blank.
pub(super) fn pick(rows: Cow<'_, [Value]>, index: usize) -> Cow<'_, Value> {
    match rows {
        Cow::Borrowed(rows) => rows
            .get(index)
            .map_or(Cow::Owned(Value::Blank), Cow::Borrowed),
        Cow::Owned(rows) => Cow::Owned(rows.into_iter().nth(index).unwrap_or_default()),
    }
}

/// A new value as the result of a function.
#[expect(
    clippy::unnecessary_wraps,
    reason = "it is the last step of functions that can fail"
)]
pub(super) fn give<'v>(value: impl Into<Value>) -> Evaluated<'v> {
    Ok(Cow::Owned(value.into()))
}
