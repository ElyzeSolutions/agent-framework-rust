//! Compares a column with a number of JSON without rounding.
//!
//! A filter can ask an integer column for `> 2.5`, or a column of floats for an integer that no float has. A cast would change the
//! question, so the question itself is written in another way: `> 2.5` is `> 2` for whole numbers.

use std::cmp::Ordering;

use serde_json::Number;

use crate::dialect::Comparison;

/// The same question for a column that has only numbers of the type `T`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Exact<T> {
    /// Compare with this number.
    Test(Comparison, T),
    /// Each number fits.
    Always,
    /// No number fits.
    Never,
}

/// The question when the number is between two numbers of the column. `below` is the next one down.
fn between<T>(how: Comparison, below: T) -> Exact<T> {
    match how {
        Comparison::Equal => Exact::Never,
        Comparison::Greater | Comparison::GreaterOrEqual => Exact::Test(Comparison::Greater, below),
        Comparison::Less | Comparison::LessOrEqual => Exact::Test(Comparison::LessOrEqual, below),
    }
}

/// The question when each number of the column is on one side. `is_above`: the number of the filter is the greatest.
fn outside<T>(how: Comparison, is_above: bool) -> Exact<T> {
    match how {
        Comparison::Equal => Exact::Never,
        Comparison::Greater | Comparison::GreaterOrEqual if is_above => Exact::Never,
        Comparison::Less | Comparison::LessOrEqual if !is_above => Exact::Never,
        _ => Exact::Always,
    }
}

/// For a column of 64 bit integers.
pub(crate) fn for_integers(how: Comparison, number: &Number) -> Exact<i64> {
    if let Some(whole) = number.as_i64() {
        return Exact::Test(how, whole);
    }
    let Some(float) = number.as_f64().filter(|_| !number.is_u64()) else {
        // Bigger than the greatest integer of the column.
        return outside(how, true);
    };
    match whole_of(float.floor()) {
        None => outside(how, float > 0.0),
        Some(floor) if float.fract() == 0.0 => Exact::Test(how, floor),
        Some(floor) => between(how, floor),
    }
}

/// For a column of 64 bit floats.
pub(crate) fn for_floats(how: Comparison, number: &Number) -> Exact<f64> {
    let whole = number.as_i64().map(i128::from);
    let whole = whole.or_else(|| number.as_u64().map(i128::from));
    let float = number.as_f64().unwrap_or(0.0);
    let Some(whole) = whole else {
        return Exact::Test(how, float);
    };
    match compare(whole, float) {
        Ordering::Equal => Exact::Test(how, float),
        Ordering::Greater => between(how, float),
        Ordering::Less => between(how, float.next_down()),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "an integer of 64 bits is always inside of 128 bits, also after it was rounded"
)]
fn compare(whole: i128, float: f64) -> Ordering {
    whole.cmp(&(float as i128))
}

/// A float without a part after the point as an integer. `None`: it is too big.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the check before it keeps the number inside of the range"
)]
fn whole_of(float: f64) -> Option<i64> {
    const LIMIT: f64 = 9_223_372_036_854_775_808.0;
    (-LIMIT..LIMIT).contains(&float).then_some(float as i64)
}

#[cfg(test)]
mod tests {
    use Comparison::{Equal, Greater, GreaterOrEqual, Less, LessOrEqual};
    use serde_json::{Value, json};

    use super::*;

    const ALL: [Comparison; 5] = [Equal, Greater, GreaterOrEqual, Less, LessOrEqual];

    fn number(value: Value) -> Number {
        match value {
            Value::Number(number) => number,
            other => panic!("{other} is not a number"),
        }
    }

    fn holds(how: Comparison, order: Ordering) -> bool {
        match how {
            Equal => order.is_eq(),
            Greater => order.is_gt(),
            GreaterOrEqual => order.is_ge(),
            Less => order.is_lt(),
            LessOrEqual => order.is_le(),
        }
    }

    /// Each value of the column gives the answer of an exact comparison.
    #[test]
    fn an_integer_column_is_compared_exactly() {
        let numbers = [
            (json!(2), 4_i128),
            (json!(2.5), 5),
            (json!(-2.5), -5),
            (json!(3.0), 6),
            (json!(0.5), 1),
            (json!(-0.0), 0),
            (json!(i64::MAX), i128::from(i64::MAX) * 2),
            (json!(u64::MAX), i128::from(u64::MAX) * 2),
            (json!(1e300), i128::MAX),
            (json!(-1e300), i128::MIN),
            (
                json!(-9_223_372_036_854_775_808.0),
                i128::from(i64::MIN) * 2,
            ),
            (
                json!(9_223_372_036_854_775_808.0),
                -i128::from(i64::MIN) * 2,
            ),
        ];
        // All numbers are doubled here, so that a half is whole.
        for (value, doubled) in numbers {
            for how in ALL {
                let question = for_integers(how, &number(value.clone()));
                for column in [i64::MIN, -3, -2, 0, 1, 2, 3, i64::MAX - 1, i64::MAX] {
                    let answer = match question {
                        Exact::Always => true,
                        Exact::Never => false,
                        Exact::Test(how, whole) => holds(how, column.cmp(&whole)),
                    };
                    let expected = holds(how, (i128::from(column) * 2).cmp(&doubled));
                    assert_eq!(answer, expected, "{column} {} {value}", how.sign());
                }
            }
        }
    }

    #[test]
    fn a_float_column_is_compared_exactly_with_a_big_integer() {
        // Floats have only each second integer here.
        let (low, high) = (9_007_199_254_740_992.0_f64, 9_007_199_254_740_994.0_f64);
        for whole in [9_007_199_254_740_993_i64, -9_007_199_254_740_993] {
            for how in ALL {
                let question = for_floats(how, &number(json!(whole)));
                for column in [low, high, -low, -high] {
                    let answer = match question {
                        Exact::Always => true,
                        Exact::Never => false,
                        Exact::Test(how, float) => holds(how, column.partial_cmp(&float).unwrap()),
                    };
                    let expected = holds(how, compare(i128::from(whole), column).reverse());
                    assert_eq!(answer, expected, "{column} {} {whole}", how.sign());
                }
            }
        }
        let small = for_floats(Greater, &number(json!(3)));
        assert_eq!(small, Exact::Test(Greater, 3.0));
        let max = for_floats(Less, &number(json!(u64::MAX)));
        assert!(matches!(max, Exact::Test(LessOrEqual, _)));
    }
}
