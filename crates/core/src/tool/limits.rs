//! The limits of one value: how large a number is, and how long a text or a list is.

use serde_json::Value;

/// The rule that the value breaks, for example with 300 for a `u8`. It comes from the schema only.
pub(super) fn broken_limit(value: &Value, schema: &Value) -> Option<String> {
    match value {
        Value::Number(number) => {
            let number = number.as_f64()?;
            let low = limit(schema, "minimum").filter(|(low, _)| number < *low);
            let high = limit(schema, "maximum").filter(|(high, _)| number > *high);
            let low = low.map(|(_, limit)| format!("must be at least {limit}"));
            low.or_else(|| high.map(|(_, limit)| format!("must be at most {limit}")))
        }
        Value::String(text) => {
            let length = || text.chars().count();
            broken_length(length, schema, ["minLength", "maxLength"], "characters")
        }
        Value::Array(items) => {
            broken_length(|| items.len(), schema, ["minItems", "maxItems"], "items")
        }
        _ => None,
    }
}

/// The limit as a number to compare, and as the schema has it.
fn limit<'a>(schema: &'a Value, name: &str) -> Option<(f64, &'a Value)> {
    let limit = schema.get(name)?;
    limit.as_f64().map(|float| (float, limit))
}

fn broken_length(
    length: impl FnOnce() -> usize,
    schema: &Value,
    [low, high]: [&str; 2],
    what: &str,
) -> Option<String> {
    let limit = |name| schema.get(name).and_then(Value::as_u64);
    let (low, high) = (limit(low), limit(high));
    // Without a limit nobody has to count.
    low.or(high)?;
    let length = length() as u64;
    if let Some(low) = low.filter(|low| length < *low) {
        return Some(format!("must have at least {low} {what}"));
    }
    let high = high.filter(|high| length > *high)?;
    Some(format!("must have at most {high} {what}"))
}
