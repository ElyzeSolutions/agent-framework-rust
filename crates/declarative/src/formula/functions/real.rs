//! Angles, exponents and logarithms. The results are floating point numbers, as in `PowerFx`.

use super::call::{Call, give};
use super::{Form, Function};
use crate::formula::error::FormulaError;
use crate::formula::eval::Evaluated;
use crate::value::{Number, Value};

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("Acos", 1, 1, |call| real(call, f64::acos)).form(Form::Each),
    Function::new("Acot", 1, 1, |call| {
        real(call, |value| std::f64::consts::FRAC_PI_2 - value.atan())
    })
    .form(Form::Each),
    Function::new("Asin", 1, 1, |call| real(call, f64::asin)).form(Form::Each),
    Function::new("Atan", 1, 1, |call| real(call, f64::atan)).form(Form::Each),
    // The horizontal part is first, as in Excel.
    Function::new("Atan2", 2, 2, |call| {
        let (x, y) = (call.number(0)?, call.number(1)?);
        if x.is_zero() && y.is_zero() {
            return Err(FormulaError::division(call.at));
        }
        finish(call, y.as_f64().atan2(x.as_f64()))
    }),
    Function::new("Cos", 1, 1, |call| real(call, f64::cos)).form(Form::Each),
    Function::new("Cot", 1, 1, |call| {
        let tangent = call.number(0)?.as_f64().tan();
        if tangent == 0.0 {
            return Err(FormulaError::division(call.at));
        }
        finish(call, tangent.recip())
    })
    .form(Form::Each),
    Function::new("Degrees", 1, 1, |call| real(call, f64::to_degrees)).form(Form::Each),
    Function::new("Exp", 1, 1, |call| real(call, f64::exp)).form(Form::Each),
    Function::new("Ln", 1, 1, |call| real(call, f64::ln)).form(Form::Each),
    Function::new("Log", 1, 2, logarithm).form(Form::Each),
    Function::new("Pi", 0, 0, |_| give(Value::float(std::f64::consts::PI))),
    Function::new("Radians", 1, 1, |call| real(call, f64::to_radians)).form(Form::Each),
    Function::new("Sin", 1, 1, |call| real(call, f64::sin)).form(Form::Each),
    Function::new("Tan", 1, 1, |call| real(call, f64::tan)).form(Form::Each),
];

fn real(call: Call<'_>, function: fn(f64) -> f64) -> Evaluated<'_> {
    finish(call, function(call.number(0)?.as_f64()))
}

/// A result that is no number, or without an end, is an error.
fn finish(call: Call<'_>, value: f64) -> Evaluated<'_> {
    call.calculated(Number::from_f64(value))
}

/// `Log(number, base)`. The base is 10 without one.
fn logarithm(call: Call<'_>) -> Evaluated<'_> {
    let value = call.number(0)?.as_f64();
    let base = if call.count() > 1 {
        call.number(1)?.as_f64()
    } else {
        10.0
    };
    let divisor = base.ln();
    if divisor == 0.0 {
        return Err(FormulaError::division(call.at));
    }
    let logarithm = value.ln();
    if base == 0.0 && logarithm != 0.0 {
        return finish(call, f64::NAN);
    }
    finish(call, logarithm / divisor)
}
