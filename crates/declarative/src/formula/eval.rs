//! Gives the value of a syntax tree.
//!
//! Values stay where they are as long as possible: a formula that reads one field of a large state copies only this field. Each step,
//! each copied value and each character counts as work, and the work of one formula has a limit.

use std::borrow::Cow;
use std::cell::Cell;
use std::cmp::Ordering;

use super::Names;
use super::clock::FormulaClock;
use super::convert;
use super::error::{FormulaError, FormulaErrorKind};
use super::format;
use super::functions::Call;
use super::options;
use super::syntax::{Expr, ExprKind, Operator};
use crate::value::{Number, Record, Value};

/// The most steps, values and characters together.
const MAX_WORK: usize = 32 * 1024 * 1024;

static BLANK: Value = Value::Blank;

pub(super) type Evaluated<'v> = Result<Cow<'v, Value>, FormulaError>;

/// The names that a formula sees.
#[derive(Clone, Copy)]
pub(super) struct Context<'v> {
    names: &'v dyn Names,
    /// A name or a field that is not there is blank.
    is_lenient: bool,
    row: Option<&'v Row<'v>>,
    work: &'v Cell<usize>,
    pub(super) clock: &'v FormulaClock,
}

/// The current row of `ForAll` and its friends.
struct Row<'v> {
    value: &'v Value,
    outer: Option<&'v Self>,
}

pub(super) fn evaluate(
    expr: &Expr,
    names: &dyn Names,
    is_lenient: bool,
    clock: &FormulaClock,
) -> Result<Value, FormulaError> {
    let work = Cell::new(0);
    let context = Context {
        names,
        is_lenient,
        row: None,
        work: &work,
        clock,
    };
    let value = context.eval(expr)?;
    // A value of the program has no dates, so only a calculated one is searched for them.
    let is_calculated = matches!(value, Cow::Owned(_));
    let value = context.own(value, expr.at)?;
    Ok(if is_calculated {
        value.without_dates()
    } else {
        value
    })
}

/// The size of a value: itself, its parts and its characters.
fn size(value: &Value) -> usize {
    1 + match value {
        Value::Text(text) => text.len(),
        Value::Record(record) => record
            .iter()
            .map(|(name, value)| name.len() + size(value))
            .sum(),
        Value::Table(rows) => rows.iter().map(size).sum(),
        _ => 0,
    }
}

impl<'v> Context<'v> {
    pub(super) fn spend(self, work: usize, at: usize) -> Result<(), FormulaError> {
        let sum = self.work.get().saturating_add(work);
        self.work.set(sum);
        if sum > MAX_WORK {
            return Err(FormulaError::new(
                FormulaErrorKind::Limit,
                at,
                "The formula needs too much work",
            ));
        }
        Ok(())
    }

    /// Counts the characters of a text that an operation reads. All other values are small or belong to a table that counts itself.
    pub(super) fn read(self, value: &Value, at: usize) -> Result<(), FormulaError> {
        self.spend(value.as_text().map_or(0, str::len), at)
    }

    /// Copies a value that belongs to the state.
    pub(super) fn own(self, value: Cow<'_, Value>, at: usize) -> Result<Value, FormulaError> {
        match value {
            Cow::Borrowed(value) => {
                self.spend(size(value), at)?;
                Ok(value.clone())
            }
            Cow::Owned(value) => Ok(value),
        }
    }

    /// Runs with one row more. Its fields hide the names of the rows around it.
    pub(super) fn in_row<T>(self, value: &Value, run: impl FnOnce(Context<'_>) -> T) -> T {
        let row = Row {
            value,
            outer: self.row,
        };
        run(Context {
            row: Some(&row),
            ..self
        })
    }

    pub(super) fn eval(self, expr: &'v Expr) -> Evaluated<'v> {
        self.spend(1, expr.at)?;
        match &expr.kind {
            ExprKind::Literal(value) => Ok(Cow::Borrowed(value)),
            ExprKind::Name(name) | ExprKind::QuotedName(name) => match self.find(name) {
                Some(value) => Ok(Cow::Borrowed(value)),
                None => self.missing(name, expr.at),
            },
            ExprKind::Field(target, name) => {
                if let Some(option) = self.option(target, name, expr.at)? {
                    return Ok(Cow::Owned(option.into()));
                }
                let target = self.eval(target)?;
                self.field(target, name, expr.at)
            }
            ExprKind::Not(inner) => {
                let is_true = self.boolean(inner)?;
                Ok(Cow::Owned(Value::Boolean(!is_true)))
            }
            ExprKind::Negative(inner) => {
                let value = self.eval(inner)?;
                result(self.operand(&value, expr.at)?.negated(), expr.at)
            }
            ExprKind::Percent(inner) => {
                let hundred = Number::from(100);
                let value = self
                    .number(inner)?
                    .calculate(crate::value::Operation::Divide, hundred);
                result(value, expr.at)
            }
            ExprKind::Chain(first, rest) => self.chain(first, rest),
            ExprKind::Call(function, arguments) => (function.run)(Call {
                context: self,
                arguments,
                at: expr.at,
            }),
            ExprKind::Record(fields) => {
                let mut record = Record::new();
                for (name, value) in fields {
                    self.spend(name.len(), expr.at)?;
                    record.insert(name.as_str(), self.owned(value)?);
                }
                Ok(Cow::Owned(record.into()))
            }
            ExprKind::Table(items) => {
                let rows: Result<Vec<_>, _> = items.iter().map(|item| self.owned(item)).collect();
                Ok(Cow::Owned(Value::Table(rows?)))
            }
            ExprKind::Template(parts) => self.join(parts.iter()),
        }
    }

    pub(super) fn owned(self, expr: &Expr) -> Result<Value, FormulaError> {
        let value = self.eval(expr)?;
        self.own(value, expr.at)
    }

    pub(super) fn boolean(self, expr: &Expr) -> Result<bool, FormulaError> {
        let value = self.eval(expr)?;
        self.read(&value, expr.at)?;
        convert::boolean(&value).map_err(|reason| FormulaError::value(expr.at, reason))
    }

    pub(super) fn number(self, expr: &Expr) -> Result<Number, FormulaError> {
        let value = self.eval(expr)?;
        self.read(&value, expr.at)?;
        convert::number(&value).map_err(|reason| FormulaError::value(expr.at, reason))
    }

    pub(super) fn text(self, expr: &'v Expr) -> Result<Cow<'v, str>, FormulaError> {
        let value = self.eval(expr)?;
        convert::text(value).map_err(|reason| FormulaError::value(expr.at, reason))
    }

    /// A number for an operator. A text with a date in the form of ISO 8601 is this date, because each date leaves a formula as one.
    pub(super) fn operand(self, value: &Value, at: usize) -> Result<Number, FormulaError> {
        self.read(value, at)?;
        let date = value
            .as_text()
            .and_then(|text| format::of_iso(text, self.clock));
        match date {
            Some(moment) => Ok(moment.into()),
            None => convert::number(value).map_err(|reason| FormulaError::value(at, reason)),
        }
    }

    /// `TimeUnit.Days` and its friends. A name of the author wins.
    fn option(
        self,
        list: &Expr,
        name: &str,
        at: usize,
    ) -> Result<Option<&'static str>, FormulaError> {
        let ExprKind::Name(list) = &list.kind else {
            return Ok(None);
        };
        let Some(names) = options::of(list).filter(|_| self.find(list).is_none()) else {
            return Ok(None);
        };
        let found = names.iter().find(|known| **known == name);
        found
            .map(|name| Some(*name))
            .ok_or_else(|| FormulaError::value(at, format!("'{list}' has no '{name}'")))
    }

    fn find(self, name: &str) -> Option<&'v Value> {
        let mut next = self.row;
        while let Some(row) = next {
            match (row.value, name) {
                (value, "ThisRecord") => return Some(value),
                (Value::Record(record), _) => {
                    if let Some(value) = record.get(name) {
                        return Some(value);
                    }
                }
                (value, "Value") => return Some(value),
                _ => {}
            }
            next = row.outer;
        }
        self.names.find(name)
    }

    fn missing(self, name: &str, at: usize) -> Evaluated<'v> {
        if self.is_lenient {
            return Ok(Cow::Borrowed(&BLANK));
        }
        let message = format!("The name '{name}' is not there");
        Err(FormulaError::new(FormulaErrorKind::Name, at, message))
    }

    fn field(self, target: Cow<'v, Value>, name: &str, at: usize) -> Evaluated<'v> {
        match target {
            Cow::Borrowed(Value::Record(record)) => match record.get(name) {
                Some(value) => Ok(Cow::Borrowed(value)),
                None => self.missing(name, at),
            },
            Cow::Owned(Value::Record(mut record)) => match record.remove(name) {
                Some(value) => Ok(Cow::Owned(value)),
                None => self.missing(name, at),
            },
            // The column of a table is a table.
            target => match &*target {
                Value::Blank => Ok(Cow::Borrowed(&BLANK)),
                Value::Table(rows) => {
                    let column = rows.iter().map(|row| match row {
                        Value::Record(record) => {
                            let value = record.get(name).unwrap_or(&BLANK);
                            self.own(Cow::Borrowed(value), at)
                        }
                        value if name == "Value" => self.own(Cow::Borrowed(value), at),
                        _ => Ok(Value::Blank),
                    });
                    Ok(Cow::Owned(Value::Table(column.collect::<Result<_, _>>()?)))
                }
                _ if name == "Value" => Ok(target),
                value => Err(FormulaError::value(
                    at,
                    format!("There is {} without the field '{name}'", value.kind()),
                )),
            },
        }
    }

    fn chain(self, first: &'v Expr, rest: &'v [(Operator, Expr)]) -> Evaluated<'v> {
        // All operators of a chain have the same strength, so the first one shows which kind of chain it is.
        match rest.first().map(|(operator, _)| *operator) {
            Some(Operator::Join) => {
                return self.join(std::iter::once(first).chain(rest.iter().map(|(_, expr)| expr)));
            }
            Some(stop @ (Operator::And | Operator::Or)) => {
                let end = stop == Operator::Or;
                for expr in std::iter::once(first).chain(rest.iter().map(|(_, expr)| expr)) {
                    if self.boolean(expr)? == end {
                        return Ok(Cow::Owned(Value::Boolean(end)));
                    }
                }
                return Ok(Cow::Owned(Value::Boolean(!end)));
            }
            _ => {}
        }
        let mut result = self.eval(first)?;
        for (operator, expr) in rest {
            let right = self.eval(expr)?;
            result = self.operate(&result, *operator, &right, expr.at)?;
        }
        Ok(result)
    }

    fn operate(self, left: &Value, operator: Operator, right: &Value, at: usize) -> Evaluated<'v> {
        self.read(left, at)?;
        self.read(right, at)?;
        let fail = |reason| FormulaError::value(at, reason);
        let numbers = || Ok((self.operand(left, at)?, self.operand(right, at)?));
        let ordered = |fits: fn(Ordering) -> bool| {
            let (left, right) = numbers()?;
            let order = left.partial_cmp(&right).unwrap_or(Ordering::Equal);
            Ok(Cow::Owned(Value::Boolean(fits(order))))
        };
        let value = match operator {
            Operator::Equal => self.equal(left, right, at).map(Value::Boolean),
            Operator::NotEqual => self.equal(left, right, at).map(|is| Value::Boolean(!is)),
            Operator::Less => return ordered(Ordering::is_lt),
            Operator::LessOrEqual => return ordered(Ordering::is_le),
            Operator::Greater => return ordered(Ordering::is_gt),
            Operator::GreaterOrEqual => return ordered(Ordering::is_ge),
            Operator::In | Operator::ExactIn => {
                self.spend(size(left).saturating_add(size(right)), at)?;
                self.is_in(left, right, operator == Operator::ExactIn, at)
                    .map(Value::Boolean)
            }
            Operator::Calculate(operation) => {
                let (left, right) = numbers()?;
                return result(left.calculate(operation, right), at);
            }
            Operator::Power => {
                let (left, right) = numbers()?;
                return result(super::functions::power(left, right), at);
            }
            // `chain` handles them.
            Operator::Join | Operator::And | Operator::Or => {
                return Err(fail("The operator is at a wrong place".to_owned()));
            }
        };
        value.map(Cow::Owned)
    }

    /// As [`convert::equal`], and a date is equal to the text with the same date.
    pub(super) fn equal(
        self,
        left: &Value,
        right: &Value,
        at: usize,
    ) -> Result<bool, FormulaError> {
        let is_date = |value: &Value| {
            value
                .as_number()
                .is_some_and(|one| one.as_moment().is_some())
        };
        let is_both = match (left, right) {
            (Value::Text(_), date) | (date, Value::Text(_)) => is_date(date),
            _ => false,
        };
        if is_both {
            return Ok(self.operand(left, at)? == self.operand(right, at)?);
        }
        convert::equal(left, right).map_err(|reason| FormulaError::value(at, reason))
    }

    /// A text in a text, or a value in a table.
    fn is_in(
        self,
        left: &Value,
        right: &Value,
        is_exact: bool,
        at: usize,
    ) -> Result<bool, FormulaError> {
        let fold = |text: &str| {
            if is_exact {
                text.to_owned()
            } else {
                text.to_lowercase()
            }
        };
        if let Value::Table(rows) = right {
            let wanted = left.as_text().map(fold);
            return Ok(rows
                .iter()
                .map(convert::single)
                .any(|row| match (&wanted, row) {
                    (Some(wanted), Value::Text(text)) => *wanted == fold(text),
                    _ => self.equal(left, row, at).unwrap_or(false),
                }));
        }
        let text = |value| {
            convert::text(Cow::Borrowed(value)).map_err(|reason| FormulaError::value(at, reason))
        };
        Ok(fold(&text(right)?).contains(&fold(&text(left)?)))
    }

    fn join(self, parts: impl Iterator<Item = &'v Expr>) -> Evaluated<'v> {
        let mut text = String::new();
        for part in parts {
            let next = self.text(part)?;
            self.spend(next.len(), part.at)?;
            text.push_str(&next);
        }
        Ok(Cow::Owned(Value::Text(text)))
    }
}

/// A calculated number. None: the calculation has no result.
pub(super) fn result<'v>(value: Option<Number>, at: usize) -> Evaluated<'v> {
    value
        .map(|number| Cow::Owned(number.into()))
        .ok_or_else(|| FormulaError::value(at, "The calculation has no result or a too large one"))
}
