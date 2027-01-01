//! Compares the tool calls of a conversation with those that somebody expects.

use std::borrow::Cow;

use agent_framework_core::types::{Arguments, FunctionCall, JsonMap};
use serde_json::{Number, Value};

use crate::checks::called_tools;
use crate::{Check, CheckResult, EvalItem};

const NONE_EXPECTED: &str = "No expected tool calls specified.";

/// The agent called each [expected tool](EvalItem::expected_tool_calls), in any order and beside others. Nobody looks at the arguments.
/// An item that expects no call passes. The name is `tool_calls_present`.
#[must_use]
pub fn tool_calls_present() -> Check {
    Check::new("tool_calls_present", |item: &EvalItem| {
        if item.expected_tool_calls.is_empty() {
            return CheckResult::new(true, NONE_EXPECTED);
        }
        let called = called_tools(item);
        let expected = item.expected_tool_calls.iter();
        let (found, missing): (Vec<_>, Vec<_>) = expected
            .map(|call| call.name.as_str())
            .partition(|name| called.contains(name));
        if missing.is_empty() {
            let text = format!("All expected tools called: {found:?} (called: {called:?})");
            return CheckResult::new(true, text);
        }
        let text = format!("Missing tool calls: {missing:?} (called: {called:?})");
        CheckResult::new(false, text)
    })
}

/// The agent called each [expected tool](EvalItem::expected_tool_calls) with the expected arguments. A call can have more arguments.
/// Numbers are equal by their value: `3` is `3.0`. An item that expects no call passes. The name is `tool_call_args_match`.
#[must_use]
pub fn tool_call_args_match() -> Check {
    Check::new("tool_call_args_match", compare_calls)
}

fn compare_calls(item: &EvalItem) -> CheckResult {
    let expected = &item.expected_tool_calls;
    if expected.is_empty() {
        return CheckResult::new(true, NONE_EXPECTED);
    }
    let mut matched = 0_usize;
    let mut lines = vec![String::new()];
    for call in expected {
        let calls: Vec<_> = item
            .tool_calls()
            .filter(|made| made.name == call.name)
            .collect();
        let (fits, what) = match &call.arguments {
            _ if calls.is_empty() => (false, "not called".to_owned()),
            None => (true, "called (args not checked)".to_owned()),
            Some(wanted) if calls.iter().any(|made| has_arguments(made, wanted)) => {
                (true, "args match".to_owned())
            }
            Some(_) => {
                let actual: Vec<_> = calls.into_iter().map(shown).collect();
                (false, format!("args mismatch (actual: {actual:?})"))
            }
        };
        matched += usize::from(fits);
        lines.push(format!("  {}: {what}", call.name));
    }
    let count = expected.len();
    if let Some(first) = lines.first_mut() {
        *first = format!("Tool call args match: {matched}/{count}");
    }
    CheckResult::new(matched == count, lines.join("\n"))
}

fn has_arguments(call: &FunctionCall, wanted: &JsonMap) -> bool {
    arguments(call).is_some_and(|actual| {
        wanted
            .iter()
            .all(|(name, value)| actual.get(name).is_some_and(|it| is_equal(it, value)))
    })
}

/// The arguments of a call. `None`: the model wrote no JSON object.
fn arguments(call: &FunctionCall) -> Option<Cow<'_, JsonMap>> {
    match &call.arguments {
        None => Some(Cow::default()),
        Some(Arguments::Map(map)) => Some(Cow::Borrowed(map)),
        Some(Arguments::Text(text)) if text.trim().is_empty() => Some(Cow::default()),
        Some(Arguments::Text(text)) => serde_json::from_str(text).ok().map(Cow::Owned),
    }
}

fn shown(call: &FunctionCall) -> String {
    match &call.arguments {
        None => "{}".to_owned(),
        Some(Arguments::Text(text)) => text.clone(),
        Some(Arguments::Map(map)) => Value::Object(map.clone()).to_string(),
    }
}

/// True when a number with a fraction has the value of a whole number. A conversion the other way would round a large one.
fn is_same_number(whole: &Number, decimal: &Number) -> bool {
    let value = whole.as_i64().map(i128::from);
    let whole = value.or_else(|| whole.as_u64().map(i128::from));
    let decimal = decimal
        .as_f64()
        .filter(|it| decimal.is_f64() && it.fract() == 0.0);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the number is whole, and one outside of the range becomes the nearest one, which no whole number of JSON has"
    )]
    let decimal = decimal.map(|it| it as i128);
    whole.is_some() && whole == decimal
}

/// A model writes `3.0` where a person expects `3`, so numbers are compared by value.
fn is_equal(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Number(one), Value::Number(other)) => {
            one == other || is_same_number(one, other) || is_same_number(other, one)
        }
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len() && one.iter().zip(other).all(|(a, b)| is_equal(a, b))
        }
        (Value::Object(one), Value::Object(other)) => {
            let is_there = |(name, value)| other.get(name).is_some_and(|it| is_equal(value, it));
            one.len() == other.len() && one.iter().all(is_there)
        }
        _ => one == other,
    }
}
