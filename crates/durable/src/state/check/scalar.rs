//! Ids and counts.

use agent_framework_core::types::Result;
use serde_json::Value;

use crate::invalid;

/// A control character of the first two blocks. An id with one can break a log line.
pub(crate) fn is_control(letter: char) -> bool {
    matches!(letter, '\0'..='\x1f' | '\x7f'..='\u{9f}')
}

/// Checks an id: 1 to 256 characters, not blank, without control characters.
pub(crate) fn check_identifier(value: &Value, name: &str) -> Result<()> {
    let is_valid = value.as_str().is_some_and(|id| {
        id.chars().count() <= 256 && !id.trim().is_empty() && !id.contains(is_control)
    });
    if is_valid {
        return Ok(());
    }
    Err(invalid(format!(
        "{name} must be a nonblank, control-free string of 1 to 256 code points."
    )))
}

/// Checks a count: a whole number from `minimum` to the largest `i64`. A number such as `2.0` is whole, too.
pub(crate) fn check_counter(value: &Value, name: &str, minimum: i64) -> Result<i64> {
    // 2^63 is the first float that is too large; the largest `i64` itself has no float.
    const TOO_LARGE: f64 = 9_223_372_036_854_775_808.0;
    let Value::Number(number) = value else {
        return Err(invalid(format!("{name} must be an integer.")));
    };
    let count = match (number.as_i64(), number.as_f64()) {
        (Some(count), _) => count,
        (None, Some(float)) if number.is_f64() && float.fract() != 0.0 => {
            return Err(invalid(format!("{name} must be a finite integer.")));
        }
        (None, Some(float)) if (-TOO_LARGE..TOO_LARGE).contains(&float) => {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the number is whole and in the range"
            )]
            let count = float as i64;
            count
        }
        (None, Some(float)) if float < 0.0 => i64::MIN,
        _ => return Err(invalid(format!("{name} exceeds the Int64 maximum."))),
    };
    if count < minimum {
        return Err(invalid(format!("{name} is below its minimum.")));
    }
    Ok(count)
}
