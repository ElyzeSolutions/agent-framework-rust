//! Checks that many programs need.

use std::collections::BTreeSet;

use crate::{Check, CheckResult, EvalItem};

/// Whether a check sees a difference between `a` and `A`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Case {
    /// `a` and `A` are the same.
    #[default]
    Ignore,
    /// They are two letters.
    Exact,
}

impl Case {
    fn fold(self, text: &str) -> String {
        match self {
            Self::Ignore => text.to_lowercase(),
            Self::Exact => text.to_owned(),
        }
    }
}

/// How many of the tools an agent must call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ToolMatch {
    /// Each of them.
    #[default]
    All,
    /// At least one of them.
    Any,
}

fn owned<T: Into<String>>(texts: impl IntoIterator<Item = T>) -> Vec<String> {
    texts.into_iter().map(Into::into).collect()
}

/// The answer has all these words. The name is `keyword_check`.
pub fn keyword_check<T: Into<String>>(keywords: impl IntoIterator<Item = T>, case: Case) -> Check {
    let keywords = owned(keywords).into_iter();
    let keywords: Vec<_> = keywords.map(|word| (case.fold(&word), word)).collect();
    Check::new("keyword_check", move |item| {
        let response = case.fold(&item.response());
        let missing = keywords.iter().filter(|(word, _)| !response.contains(word));
        let missing: Vec<_> = missing.map(|(_, word)| word).collect();
        if missing.is_empty() {
            CheckResult::new(true, "All keywords found")
        } else {
            CheckResult::new(false, format!("Missing keywords: {missing:?}"))
        }
    })
}

/// The agent called these tools, in any order and beside others. The name is `tool_called`.
pub fn tool_called_check<T: Into<String>>(
    tools: impl IntoIterator<Item = T>,
    how_many: ToolMatch,
) -> Check {
    let tools = owned(tools);
    Check::new("tool_called", move |item| {
        let called = called_tools(item);
        let (found, missing): (Vec<_>, Vec<_>) =
            tools.iter().partition(|tool| called.contains(&***tool));
        match how_many {
            ToolMatch::All if missing.is_empty() => {
                CheckResult::new(true, format!("All expected tools called: {called:?}"))
            }
            ToolMatch::All => CheckResult::new(
                false,
                format!("Expected tools not called: {missing:?} (called: {called:?})"),
            ),
            ToolMatch::Any if found.is_empty() => CheckResult::new(
                false,
                format!("None of expected tools called: {tools:?} (called: {called:?})"),
            ),
            ToolMatch::Any => CheckResult::new(true, format!("Expected tool found: {found:?}")),
        }
    })
}

/// The agent called at least one tool. The name is `any_tool_called`.
#[must_use]
pub fn any_tool_called_check() -> Check {
    Check::new("any_tool_called", |item: &EvalItem| {
        let called = called_tools(item);
        if called.is_empty() {
            CheckResult::new(false, "No tool calls found in conversation")
        } else {
            CheckResult::new(true, format!("Tools called: {called:?}"))
        }
    })
}

/// The answer has at least this many characters, without the white space around it. The name is `non_empty`.
#[must_use]
pub fn non_empty_check(minimum: usize) -> Check {
    Check::new("non_empty", move |item| {
        let length = item.response().trim().chars().count();
        let passed = length >= minimum;
        let relation = if passed { "meets" } else { "is below" };
        CheckResult::new(
            passed,
            format!("Response length {length} {relation} minimum {minimum}"),
        )
    })
}

/// The answer has the [expected output](EvalItem::expected_output) somewhere in it. An item without one fails. The name is
/// `contains_expected`.
#[must_use]
pub fn contains_expected_check(case: Case) -> Check {
    Check::new("contains_expected", move |item: &EvalItem| {
        let expected = item.expected_output.as_deref().unwrap_or_default();
        if expected.is_empty() {
            return CheckResult::new(false, "The expected output is not set.");
        }
        let passed = case.fold(&item.response()).contains(&case.fold(expected));
        let verb = if passed {
            "contains"
        } else {
            "does not contain"
        };
        CheckResult::new(
            passed,
            format!("Response {verb} expected output: {expected:?}"),
        )
    })
}

/// The conversation has an image. The name is `has_image_content`.
#[must_use]
pub fn has_image_check() -> Check {
    Check::new("has_image_content", |item: &EvalItem| {
        if item.has_image() {
            CheckResult::new(true, "Conversation contains image content")
        } else {
            CheckResult::new(false, "No image content found in conversation")
        }
    })
}

pub(crate) fn called_tools(item: &EvalItem) -> BTreeSet<&str> {
    item.tool_calls().map(|call| call.name.as_str()).collect()
}
