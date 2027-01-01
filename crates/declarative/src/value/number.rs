//! Numbers as in `PowerFx`: a formula counts in decimals, and a number of the program can be a floating point number.

use std::cmp::Ordering;
use std::fmt;

use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};

use super::date::{DateKind, Moment};

/// One number. It is always finite.
#[derive(Clone, Copy)]
pub struct Number(Kind);

#[derive(Clone, Copy)]
enum Kind {
    /// Up to 28 digits without a rounding error.
    Decimal(Decimal),
    /// A number that came as a floating point number, or a result with one.
    Float(f64),
    /// A date inside of a formula. No value outside has it.
    Moment(Moment),
}

/// One of the operations with two numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

impl Number {
    /// None: the value is not finite.
    #[must_use]
    pub fn from_f64(value: f64) -> Option<Self> {
        value.is_finite().then_some(Self(Kind::Float(value)))
    }

    pub(crate) const fn from_decimal(value: Decimal) -> Self {
        Self(Kind::Decimal(value))
    }

    /// The date as its number of days.
    fn plain(self) -> Kind {
        match self.0 {
            Kind::Moment(moment) => Kind::Decimal(moment.days()),
            kind => kind,
        }
    }

    /// The same number without being a date.
    pub(crate) fn as_plain(self) -> Self {
        Self(self.plain())
    }

    pub(crate) fn as_moment(self) -> Option<Moment> {
        match self.0 {
            Kind::Moment(moment) => Some(moment),
            Kind::Decimal(_) | Kind::Float(_) => None,
        }
    }

    /// Reads digits with an optional sign, fraction and exponent.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
        // No "inf", no "nan", no "1_000".
        if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.')
            || digits
                .bytes()
                .any(|byte| !matches!(byte, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'))
        {
            return None;
        }
        let decimal = if digits.contains(['e', 'E']) {
            Decimal::from_scientific(text).ok()
        } else {
            Decimal::from_str_exact(text).ok()
        };
        match decimal {
            Some(decimal) => Some(Self(Kind::Decimal(decimal))),
            None => text.parse().ok().and_then(Self::from_f64),
        }
    }

    /// The nearest floating point number.
    #[must_use]
    pub fn as_f64(self) -> f64 {
        match self.0 {
            // Without the zeros at the end, equal decimals give the same number.
            Kind::Decimal(value) => value.normalize().to_f64().unwrap_or_default(),
            Kind::Float(value) => value,
            Kind::Moment(moment) => moment.days().to_f64().unwrap_or_default(),
        }
    }

    /// The whole number, when it is one and fits.
    #[must_use]
    pub fn as_i64(self) -> Option<i64> {
        self.is_whole().then(|| self.truncated())?
    }

    /// The part before the point, when it fits.
    #[must_use]
    pub fn truncated(self) -> Option<i64> {
        self.to_decimal()?.trunc().to_i64()
    }

    /// True for a number without a fraction.
    #[must_use]
    pub fn is_whole(self) -> bool {
        match self.0 {
            Kind::Decimal(value) => value.fract().is_zero(),
            Kind::Float(value) => value.fract() == 0.0,
            Kind::Moment(moment) => moment.days().fract().is_zero(),
        }
    }

    /// True for zero.
    #[must_use]
    pub fn is_zero(self) -> bool {
        match self.0 {
            Kind::Decimal(value) => value.is_zero(),
            Kind::Float(value) => value == 0.0,
            Kind::Moment(moment) => moment.millis() == 0,
        }
    }

    /// True for a floating point number.
    #[must_use]
    pub fn is_float(self) -> bool {
        matches!(self.0, Kind::Float(_))
    }

    /// None: the number is too large for a decimal.
    pub(crate) fn to_decimal(self) -> Option<Decimal> {
        match self.0 {
            Kind::Decimal(value) => Some(value),
            Kind::Float(value) => Decimal::from_f64(value),
            Kind::Moment(moment) => Some(moment.days()),
        }
    }

    /// Changes the number as a decimal. A number that is too large for that goes through the second function.
    pub(crate) fn map(
        self,
        decimal: impl FnOnce(Decimal) -> Decimal,
        float: impl FnOnce(f64) -> f64,
    ) -> Option<Self> {
        match self.0 {
            Kind::Decimal(value) => Some(Self(Kind::Decimal(decimal(value)))),
            Kind::Float(value) => Self::from_f64(float(value)),
            Kind::Moment(moment) => Some(Self::from_decimal(decimal(moment.days()))),
        }
    }

    /// None: the date is outside of the calendar.
    pub(crate) fn negated(self) -> Option<Self> {
        Some(Self(match self.0 {
            Kind::Decimal(value) => Kind::Decimal(-value),
            Kind::Float(value) => Kind::Float(-value),
            Kind::Moment(moment) => Kind::Moment(moment.negated()?),
        }))
    }

    /// True for a sum or a difference that is a date again. The difference of two dates is a number.
    fn makes_date(self, operation: Operation, other: Self) -> bool {
        let is_time = |number: Self| {
            let moment = number.as_moment();
            moment.map(|moment| moment.kind() == DateKind::Time)
        };
        match (operation, is_time(self), is_time(other)) {
            (Operation::Subtract, Some(left), Some(right)) => left != right,
            (Operation::Add | Operation::Subtract, left, right) => {
                left.is_some() || right.is_some()
            }
            _ => false,
        }
    }

    /// The sum of a date and a time or a number of days, or the difference.
    fn calculate_date(self, operation: Operation, other: Self) -> Option<Self> {
        let is_sum = operation == Operation::Add;
        let moment = match (self.as_moment(), other.as_moment()) {
            (Some(left), Some(right)) if is_sum => left.plus(right),
            (Some(left), Some(right)) if left.kind() != DateKind::Time => left.minus_time(right),
            (Some(left), None) if is_sum => left.plus_days(other.to_decimal()?),
            (Some(left), None) => left.plus_days(-other.to_decimal()?),
            (None, Some(right)) if is_sum => right.plus_days(self.to_decimal()?),
            _ => None,
        };
        moment.map(Self::from)
    }

    /// None: the result is too large, or a division by zero.
    pub(crate) fn calculate(self, operation: Operation, other: Self) -> Option<Self> {
        if matches!(operation, Operation::Divide | Operation::Remainder) && other.is_zero() {
            return None;
        }
        if self.makes_date(operation, other) {
            return self.calculate_date(operation, other);
        }
        if let (Kind::Decimal(left), Kind::Decimal(right)) = (self.plain(), other.plain()) {
            let result = match operation {
                Operation::Add => left.checked_add(right),
                Operation::Subtract => left.checked_sub(right),
                Operation::Multiply => left.checked_mul(right),
                Operation::Divide => left.checked_div(right),
                Operation::Remainder => left.checked_rem(right),
            };
            return result.map(Self::from_decimal);
        }
        let (left, right) = (self.as_f64(), other.as_f64());
        Self::from_f64(match operation {
            Operation::Add => left + right,
            Operation::Subtract => left - right,
            Operation::Multiply => left * right,
            Operation::Divide => left / right,
            Operation::Remainder => left % right,
        })
    }

    /// The number for a key: equal numbers have equal keys, and two keys that are equal to a third one are equal. A floating point
    /// number is the decimal with its shortest digits, so `0.1` of JSON is the `0.1` of a formula.
    pub(super) fn key(self) -> (Option<Decimal>, u64) {
        let number = match self.plain() {
            Kind::Float(value) => Self::parse(&value.to_string()).unwrap_or(self),
            kind => Self(kind),
        };
        match number.0 {
            Kind::Decimal(value) if value.is_zero() => (Some(Decimal::ZERO), 0),
            Kind::Decimal(value) => (Some(value.normalize()), 0),
            // Too large or too small for a decimal.
            _ => (None, number.as_f64().to_bits()),
        }
    }

    /// Reads a number of JSON.
    #[must_use]
    pub fn from_json(number: &serde_json::Number) -> Self {
        let whole = number
            .as_i64()
            .map(Decimal::from)
            .or_else(|| number.as_u64().map(Decimal::from));
        match whole {
            Some(whole) => Self(Kind::Decimal(whole)),
            None => Self(Kind::Float(number.as_f64().unwrap_or_default())),
        }
    }

    /// A whole decimal is a whole number in JSON. Everything else is a number with a fraction.
    #[must_use]
    pub fn to_json(self) -> serde_json::Number {
        if let Kind::Decimal(value) = self.plain()
            && value.fract().is_zero()
        {
            if let Some(whole) = value.to_i64() {
                return whole.into();
            }
            if let Some(whole) = value.to_u64() {
                return whole.into();
            }
        }
        // Always finite, so the zero is never used.
        serde_json::Number::from_f64(self.as_f64()).unwrap_or_else(|| 0.into())
    }
}

impl From<Moment> for Number {
    fn from(moment: Moment) -> Self {
        Self(Kind::Moment(moment))
    }
}

impl Default for Number {
    fn default() -> Self {
        Self(Kind::Decimal(Decimal::ZERO))
    }
}

impl PartialEq for Number {
    fn eq(&self, other: &Self) -> bool {
        self.partial_cmp(other) == Some(Ordering::Equal)
    }
}

impl PartialOrd for Number {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        match (self.plain(), other.plain()) {
            (Kind::Decimal(left), Kind::Decimal(right)) => left.partial_cmp(&right),
            _ => self.as_f64().partial_cmp(&other.as_f64()),
        }
    }
}

macro_rules! from_whole {
    ($($kind:ty),*) => {$(
        impl From<$kind> for Number {
            fn from(value: $kind) -> Self {
                Self(Kind::Decimal(Decimal::from(value)))
            }
        }
    )*};
}
from_whole!(i32, i64, u32, u64, usize);

/// Without zeros at the end: `2.50` is `2.5`.
impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Kind::Decimal(value) => value.normalize().fmt(f),
            Kind::Float(value) => value.fmt(f),
            Kind::Moment(moment) => moment.fmt(f),
        }
    }
}

impl fmt::Debug for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
