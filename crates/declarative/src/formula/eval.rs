//! Gives the value of a syntax tree.
//!
//! Values stay where they are as long as possible: a formula that reads one field of a large state copies only this field. Each step,
//! each copied value and each character counts as work, and the work of one formula has a limit.

use std::borrow::Cow;
use std::cell::Cell;
use std::cmp::Ordering;

use super::convert;
use super::error::{FormulaError, FormulaErrorKind, code};
use super::format;
use super::functions::Call;
use super::options;
use super::syntax::{Expr, ExprKind, Operator};
use super::{Names, Sources};
use crate::value::{Number, Operation, Record, Value};

/// The most steps, values and characters together.
const MAX_WORK: usize = 32 * 1024 * 1024;

/// The work of a value that gets a place in a table or a record. It needs memory there, much more than the step that makes it, so the limit
/// of work is also a limit of memory: about 250 MB for a table of small records.
pub(super) const PLACE: usize = 16;

pub(super) static BLANK: Value = Value::Blank;

pub(super) type Evaluated<'v> = Result<Cow<'v, Value>, FormulaError>;

/// The names that a formula sees.
#[derive(Clone, Copy)]
pub(super) struct Context<'v> {
    names: &'v dyn Names,
    /// A name or a field that is not there is blank.
    is_lenient: bool,
    row: Option<&'v Row<'v>>,
    work: &'v Cell<usize>,
    pub(super) sources: Sources<'v>,
}

/// The current row of `ForAll` and its friends.
struct Row<'v> {
    value: &'v Value,
    scope: Scope<'v>,
    outer: Option<&'v Self>,
}

/// Which names a row gives to a formula.
#[derive(Clone, Copy)]
pub(super) enum Scope<'v> {
    /// Its fields, and `ThisRecord` for the row itself.
    Fields,
    /// Only this name, for the row itself: `Local.orders As Order`.
    Named(&'v str),
    /// Only its fields. It is no row of the author, but holds names such as `FirstError`.
    Names,
}

pub(super) fn evaluate(
    expr: &Expr,
    names: &dyn Names,
    is_lenient: bool,
    sources: Sources<'_>,
) -> Result<Value, FormulaError> {
    let work = Cell::new(0);
    let context = Context {
        names,
        is_lenient,
        row: None,
        work: &work,
        sources,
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

/// The size of a value: its characters, and this number for itself and for each part.
fn size(value: &Value, each: usize) -> usize {
    each + match value {
        Value::Text(text) => text.len(),
        Value::Record(record) => record
            .iter()
            .map(|(name, value)| each + name.len() + size(value, each))
            .sum(),
        Value::Table(rows) => rows.iter().map(|row| size(row, each)).sum(),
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
                self.spend(size(value, PLACE), at)?;
                Ok(value.clone())
            }
            Cow::Owned(value) => Ok(value),
        }
    }

    /// Runs with one row more. Its names hide the ones of the rows around it.
    pub(super) fn in_row<T>(
        self,
        value: &Value,
        scope: Scope<'_>,
        run: impl FnOnce(Context<'_>) -> T,
    ) -> T {
        let row = Row {
            value,
            scope,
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
            ExprKind::Field(target, name) => match self.option(target, name, expr.at)? {
                Some(option) => Ok(Cow::Owned(option)),
                None => self.field(self.eval(target)?, name, expr.at),
            },
            ExprKind::Not(inner) => {
                let is_true = self.boolean(inner)?;
                Ok(Cow::Owned(Value::Boolean(!is_true)))
            }
            ExprKind::Negative(inner) => self.negative(inner, expr.at),
            ExprKind::Percent(inner) => self.percent(inner),
            // The function around it reads the name.
            ExprKind::As(inner, _) => self.eval(inner),
            ExprKind::Chain(first, rest) => self.chain(first, rest),
            ExprKind::Call(function, arguments) => function.start(Call {
                context: self,
                arguments,
                given: None,
                at: expr.at,
            }),
            ExprKind::Record(fields) => self.record(fields, expr.at),
            ExprKind::Table(items) => self.table(items, expr.at),
            ExprKind::Template(parts) => self.join(parts.iter()),
        }
    }

    fn negative(self, inner: &'v Expr, at: usize) -> Evaluated<'v> {
        let value = self.eval(inner)?;
        result(self.operand(&value, at)?.negated(), at)
    }

    fn percent(self, inner: &'v Expr) -> Evaluated<'v> {
        let value = self.eval(inner)?;
        let number = self.to_number(&value, inner.at)?;
        result(number.calculate(Operation::Divide, 100.into()), inner.at)
    }

    fn record(self, fields: &[(String, Expr)], at: usize) -> Evaluated<'v> {
        let mut record = Record::new();
        self.spend(PLACE, at)?;
        for (name, value) in fields {
            self.spend(2 * PLACE + name.len(), at)?;
            record.insert(name.as_str(), self.owned(value)?);
        }
        Ok(Cow::Owned(record.into()))
    }

    fn table(self, items: &[Expr], at: usize) -> Evaluated<'v> {
        self.spend(items.len() * PLACE, at)?;
        let rows: Result<Vec<_>, _> = items.iter().map(|item| self.owned(item)).collect();
        Ok(Cow::Owned(Value::Table(rows?)))
    }

    pub(super) fn owned(self, expr: &Expr) -> Result<Value, FormulaError> {
        let value = self.eval(expr)?;
        self.own(value, expr.at)
    }

    pub(super) fn boolean(self, expr: &Expr) -> Result<bool, FormulaError> {
        let value = self.eval(expr)?;
        self.to_boolean(&value, expr.at)
    }

    pub(super) fn to_boolean(self, value: &Value, at: usize) -> Result<bool, FormulaError> {
        self.read(value, at)?;
        convert::boolean(value).map_err(|reason| FormulaError::value(at, reason))
    }

    pub(super) fn to_number(self, value: &Value, at: usize) -> Result<Number, FormulaError> {
        self.read(value, at)?;
        convert::number(value).map_err(|reason| FormulaError::value(at, reason))
    }

    /// A number for an operator. A text with a date in the form of ISO 8601 is this date, because each date leaves a formula as one.
    pub(super) fn operand(self, value: &Value, at: usize) -> Result<Number, FormulaError> {
        self.read(value, at)?;
        let date = value
            .as_text()
            .and_then(|text| format::of_iso(text, self.sources.clock));
        match date {
            Some(moment) => Ok(moment.into()),
            None => convert::number(value).map_err(|reason| FormulaError::value(at, reason)),
        }
    }

    /// `TimeUnit.Days` and its friends. A name of the author wins.
    fn option(self, list: &Expr, name: &str, at: usize) -> Result<Option<Value>, FormulaError> {
        let ExprKind::Name(list) = &list.kind else {
            return Ok(None);
        };
        if options::of(list).is_none() || self.find(list).is_some() {
            return Ok(None);
        }
        let value = options::value(list, name);
        value
            .map(Some)
            .ok_or_else(|| FormulaError::value(at, format!("'{list}' has no '{name}'")))
    }

    fn find(self, name: &str) -> Option<&'v Value> {
        let mut next = self.row;
        while let Some(row) = next {
            next = row.outer;
            let field = row.value.get(name);
            let found = match row.scope {
                Scope::Named(known) => (known == name).then_some(row.value),
                Scope::Names => field,
                Scope::Fields => {
                    let is_single = name == "Value" && row.value.as_record().is_none();
                    if is_single || name == "ThisRecord" {
                        Some(row.value)
                    } else {
                        field
                    }
                }
            };
            if found.is_some() {
                return found;
            }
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
                    self.spend(rows.len() * PLACE, at)?;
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
                self.spend(size(left, 1).saturating_add(size(right, 1)), at)?;
                self.is_in(left, right, operator == Operator::ExactIn, at)
                    .map(Value::Boolean)
            }
            Operator::Calculate(operation) => {
                let (left, right) = numbers()?;
                if operation == Operation::Divide && right.is_zero() {
                    return Err(FormulaError::division(at));
                }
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
            let next = to_text(self.eval(part)?, part.at)?;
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
        .ok_or_else(|| {
            let message = "The calculation has no result or a too large one";
            FormulaError::coded(at, code::NUMERIC, message)
        })
}

pub(super) fn to_text(value: Cow<'_, Value>, at: usize) -> Result<Cow<'_, str>, FormulaError> {
    convert::text(value).map_err(|reason| FormulaError::value(at, reason))
}
