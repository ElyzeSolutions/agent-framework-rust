//! What a function sees of its call. An argument is not evaluated before the function asks for it.

use std::borrow::Cow;

use crate::formula::clock::FormulaClock;
use crate::formula::convert;
use crate::formula::error::FormulaError;
use crate::formula::eval::{self, Context, Evaluated, PLACE, Scope};
use crate::formula::format::{AMERICAN, Language};
use crate::formula::options;
use crate::formula::random::FormulaRandom;
use crate::formula::syntax::{Expr, ExprKind};
use crate::value::{Number, Record, Value};

/// One call of a function.
#[derive(Clone, Copy)]
pub(in crate::formula) struct Call<'v> {
    pub context: Context<'v>,
    pub arguments: &'v [Expr],
    /// The values of the arguments, when somebody evaluated them before.
    pub given: Option<&'v [Cow<'v, Value>]>,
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

    pub(super) fn clock(&self) -> &'v FormulaClock {
        self.context.sources.clock
    }

    /// The random numbers. Each one is as much work as some steps.
    pub(super) fn random(&self) -> Found<&'v FormulaRandom> {
        self.spend(PLACE)?;
        Ok(self.context.sources.random)
    }

    /// The place of an argument for an error.
    fn at(&self, index: usize) -> usize {
        self.arguments
            .get(index)
            .map_or(self.at, |argument| argument.at)
    }

    pub(super) fn value(&self, index: usize) -> Evaluated<'v> {
        let Some(given) = self.given else {
            return self.context.eval(self.argument(index)?);
        };
        let value = given.get(index);
        let value = value.ok_or_else(|| self.fail("An argument is missing"))?;
        Ok(Cow::Borrowed(value))
    }

    pub(super) fn owned(&self, index: usize) -> Found<Value> {
        self.context.owned(self.argument(index)?)
    }

    pub(super) fn boolean(&self, index: usize) -> Found<bool> {
        let value = self.value(index)?;
        self.context.to_boolean(&value, self.at(index))
    }

    pub(super) fn number(&self, index: usize) -> Found<Number> {
        let value = self.value(index)?;
        self.context.to_number(&value, self.at(index))
    }

    /// The text of an argument. Its characters count as work, because the function reads them.
    pub(super) fn text(&self, index: usize) -> Found<Cow<'v, str>> {
        self.text_of(self.value(index)?, index)
    }

    /// The same for the value of an argument that the function has already. A second evaluation could give another value.
    pub(super) fn text_of<'t>(&self, value: Cow<'t, Value>, index: usize) -> Found<Cow<'t, str>> {
        let text = eval::to_text(value, self.at(index))?;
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

    /// Runs with one row more. The table can have a name for it: `Local.orders As Order`.
    pub(super) fn in_row<T>(&self, row: &Value, run: impl FnOnce(Call<'_>) -> T) -> T {
        let scope = match self.arguments.first().map(|table| &table.kind) {
            Some(ExprKind::As(_, name)) => Scope::Named(name),
            _ => Scope::Fields,
        };
        self.within(row, scope, run)
    }

    /// Runs with more names, such as `FirstError`.
    pub(super) fn with_names<T>(&self, names: Record, run: impl FnOnce(Call<'_>) -> T) -> T {
        self.within(&names.into(), Scope::Names, run)
    }

    fn within<T>(&self, row: &Value, scope: Scope<'_>, run: impl FnOnce(Call<'_>) -> T) -> T {
        let (arguments, at) = (self.arguments, self.at);
        self.context.in_row(row, scope, |context| {
            run(Call {
                context,
                arguments,
                given: None,
                at,
            })
        })
    }

    /// Counts places in a table or a record.
    pub(super) fn reserve(&self, places: usize) -> Found<()> {
        self.spend(places.saturating_mul(PLACE))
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
        self.option_of(self.value(index)?, index, names)
    }

    /// The same for the value of an argument that the function has already.
    pub(super) fn option_of(
        &self,
        value: Cow<'_, Value>,
        index: usize,
        names: &'static [&'static str],
    ) -> Found<&'static str> {
        let found = options::find(names, &self.text_of(value, index)?);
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
        eval::result(number, self.at)
    }

    pub(super) fn equal(&self, left: &Value, right: &Value) -> Found<bool> {
        self.context.read(left, self.at)?;
        self.context.equal(left, right, self.at)
    }
}

/// The value of a column in a row. A row that is no record has only the column `Value`.
pub(super) fn cell<'r>(row: &'r Value, column: &str) -> Option<&'r Value> {
    match row {
        Value::Record(record) => record.get(column),
        value => (column == "Value").then_some(value),
    }
}

/// The name of a column, with or without quotes.
pub(super) fn column(expr: &Expr) -> Found<&str> {
    match &expr.kind {
        ExprKind::Name(name)
        | ExprKind::QuotedName(name)
        | ExprKind::Literal(Value::Text(name)) => Ok(name),
        _ => Err(FormulaError::value(
            expr.at,
            "The name of a column is necessary",
        )),
    }
}

/// The value of a row that has only one column.
pub(super) fn single(row: &Value) -> &Value {
    convert::single(row)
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
