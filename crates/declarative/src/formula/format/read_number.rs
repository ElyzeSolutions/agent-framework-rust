//! Reads a number that a person wrote: `1,234.50`, `(12)`, `$5`, `12%`.

use super::language::Language;
use crate::value::{Number, Operation};

/// The number of a text. None: it is no number in this language.
pub(in crate::formula) fn read(text: &str, language: Language) -> Option<Number> {
    let mut rest = text.trim();
    let mut is_percent = take_percent(&mut rest);
    let is_negative = rest.starts_with('-');
    let has_sign = is_negative || rest.starts_with('+');
    if has_sign {
        rest = rest.get(1..)?.trim();
        // `-%5` is the same as `%-5`.
        is_percent = is_percent || take_percent(&mut rest);
    }
    let number = read_plain(rest, language, has_sign)?;
    let number = if is_negative {
        number.negated()?
    } else {
        number
    };
    if is_percent {
        number.calculate(Operation::Divide, 100.into())
    } else {
        Some(number)
    }
}

/// A sign for percent can be at one of the ends.
fn take_percent(text: &mut &str) -> bool {
    let rest = text.strip_prefix('%').or_else(|| text.strip_suffix('%'));
    if let Some(rest) = rest {
        *text = rest.trim();
    }
    rest.is_some()
}

/// The number without percent and without a sign in front.
fn read_plain(text: &str, language: Language, mut has_sign: bool) -> Option<Number> {
    let mut rest = text;
    let mut is_negative = false;
    if let Some(inner) = rest.strip_prefix('(') {
        rest = inner.strip_suffix(')')?.trim();
        is_negative = true;
        has_sign = true;
    }
    if !language.currency.is_empty() {
        let money = language.currency;
        let inner = rest.strip_prefix(money);
        rest = inner.or_else(|| rest.strip_suffix(money)).unwrap_or(rest);
        rest = rest.trim();
    }
    if !has_sign {
        let inner = rest.strip_prefix('-').or_else(|| rest.strip_suffix('-'));
        if let Some(inner) = inner {
            rest = inner.trim();
            is_negative = true;
        } else if let Some(inner) = rest.strip_suffix('+') {
            rest = inner.trim();
        }
    }
    let number = Number::parse(&digits(rest, language)?)?;
    if is_negative {
        number.negated()
    } else {
        Some(number)
    }
}

/// The same digits as a formula writes them: without groups, and with a point.
fn digits(text: &str, language: Language) -> Option<String> {
    let is_space = |c: char| matches!(c, ' ' | '\u{a0}' | '\u{202f}');
    let has_spaces = language.group.chars().all(is_space);
    let is_group = |c: char| language.group.starts_with(c) || has_spaces && is_space(c);
    let mut result = String::with_capacity(text.len());
    let mut has_digit = false;
    let mut has_point = false;
    for (at, sign) in text.char_indices() {
        match sign {
            '0'..='9' => {
                has_digit = true;
                result.push(sign);
            }
            'e' | 'E' if has_digit => {
                let exponent = text.get(at + 1..)?;
                let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
                let is_number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
                return is_number.then(|| format!("{result}e{exponent}"));
            }
            _ if sign == language.decimal && !has_point => {
                has_point = true;
                result.push('.');
            }
            _ if is_group(sign) && has_digit && !has_point => {}
            _ => return None,
        }
    }
    has_digit.then_some(result)
}
