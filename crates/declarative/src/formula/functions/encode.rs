//! Numbers with the base 16, characters, and texts for an address or a web page.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use super::call::{Call, give};
use super::{Form, Function};
use crate::formula::error::{FormulaError, code};
use crate::formula::eval::Evaluated;
use crate::formula::format::html;
use crate::value::Value;

/// The digits of a number with the base 16. The largest digits count as negative numbers, as in Excel.
const DIGITS: usize = 10;
const END: i64 = 1 << 40;
const HALF: i64 = END / 2;

/// Everything except letters, digits and `-._~`.
const ADDRESS: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(super) const FUNCTIONS: &[Function] = &[
    Function::new("Dec2Hex", 1, 2, to_hex).form(Form::Each),
    Function::new("EncodeHTML", 1, 1, |call| {
        let text = call.text(0)?;
        // `&quot;` has six characters.
        call.spend(text.len().saturating_mul(6))?;
        give(html::encode(&text))
    }),
    Function::new("EncodeUrl", 1, 1, |call| {
        let text = call.text(0)?;
        // `%20` has three characters.
        call.spend(text.len().saturating_mul(3))?;
        give(utf8_percent_encode(&text, ADDRESS).to_string())
    }),
    Function::new("Hex2Dec", 1, 1, from_hex).form(Form::Each),
    Function::new("PlainText", 1, 1, |call| {
        let text = call.text(0)?;
        // Each kind of tag reads the text one time.
        call.spend(text.len().saturating_mul(html::STEPS))?;
        give(html::plain(&text))
    }),
    Function::new("UniChar", 1, 1, |call| {
        let place = call.number(0)?.truncated();
        let place = place.and_then(|place| u32::try_from(place).ok());
        let place = place.filter(|place| (1..=0x0010_FFFF).contains(place));
        let place = place
            .ok_or_else(|| call.fail("The number of a character is 1 to 1114111 in Unicode"))?;
        let character = char::from_u32(place).ok_or_else(|| {
            let message = "This number is only a half of a character";
            FormulaError::coded(call.at, code::NOT_APPLICABLE, message)
        })?;
        give(character.to_string())
    })
    .form(Form::Each),
];

/// `Dec2Hex(number, places)`.
fn to_hex(call: Call<'_>) -> Evaluated<'_> {
    let fail = |text: &str| FormulaError::coded(call.at, code::NUMERIC, text);
    let number = call.number(0)?.map(|value| value.floor(), f64::floor);
    let number = number.and_then(crate::value::Number::truncated);
    let number = number
        .filter(|number| (-HALF..HALF).contains(number))
        .ok_or_else(|| fail("The number has more than 10 digits with the base 16"))?;
    let digits = format!("{:X}", number.rem_euclid(END));
    if call.count() < 2 {
        return give(digits);
    }
    let places = call.number(1)?.truncated();
    let places = places.and_then(|places| usize::try_from(places).ok());
    let places = places
        .filter(|places| (1..=DIGITS).contains(places))
        .ok_or_else(|| fail("The number of places is 1 to 10"))?;
    if number >= 0 && digits.len() > places {
        return Err(fail("The number needs more places"));
    }
    give(format!("{digits:0>places$}"))
}

fn from_hex(call: Call<'_>) -> Evaluated<'_> {
    let text = call.text(0)?;
    let text = text.trim();
    if text.is_empty() {
        return give(0);
    }
    let is_number = text.len() <= DIGITS && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    let number = i64::from_str_radix(text, 16).ok().filter(|_| is_number);
    let number = number.ok_or_else(|| {
        let message = "The text is no number with at most 10 digits of the base 16";
        FormulaError::coded(call.at, code::NUMERIC, message)
    })?;
    // `PowerFx` counts the half itself as a positive number.
    give(Value::from(if number > HALF {
        number - END
    } else {
        number
    }))
}
