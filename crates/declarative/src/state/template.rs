//! Values in a text: `Hello {Local.name}`.

use std::borrow::Cow;

use agent_framework_core::types::Result;

use crate::formula::{Formula, FormulaError, FormulaLimits};

/// The longest function call in a text, in bytes. So the search for its end is short, also when a text has many braces.
const LONGEST_CALL: usize = 1_000;

/// How many closing braces can be the end of a call: a record in it has one, too.
const MOST_ENDS: usize = 4;

/// What stands between two braces.
pub(super) enum Slot<'t> {
    /// `{Local.name}`
    Path(&'t str),
    /// `{Upper(Local.name)}`
    Call(Box<Formula>),
}

/// Puts a value at the place of each `{Path.of.a.value}` and of each function call. Other braces stay as they are, and a value is never
/// read as a template.
///
/// None: the text gets longer than `limit` characters. A short template can name a long value many times.
pub(super) fn fill<'v>(
    template: &str,
    limit: usize,
    mut value: impl FnMut(Slot<'_>) -> Result<Cow<'v, str>>,
) -> Result<Option<String>> {
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    let mut length = 0_usize;
    let mut is_too_long = |more: &str| {
        length = length.saturating_add(more.chars().count());
        length > limit
    };
    while let Some((before, after)) = rest.split_once('{') {
        text.push_str(before);
        let (piece, after) = match path_at_start(after).or_else(|| call_at_start(after)) {
            Some((slot, after)) => (value(slot)?, after),
            None => (Cow::Borrowed("{"), after),
        };
        if is_too_long(before) || is_too_long(&piece) {
            return Ok(None);
        }
        text.push_str(&piece);
        rest = after;
    }
    if is_too_long(rest) {
        return Ok(None);
    }
    text.push_str(rest);
    Ok(Some(text))
}

/// The function calls in a text.
pub(crate) fn calls_in(template: &str) -> Vec<Formula> {
    let mut calls = Vec::new();
    let read = fill(template, usize::MAX, |slot| {
        if let Slot::Call(call) = slot {
            calls.push(*call);
        }
        Ok(Cow::Borrowed(""))
    });
    debug_assert!(read.is_ok(), "nothing in it fails");
    calls
}

/// Checks the size of all paths and calls in a text.
///
/// # Errors
///
/// The first one that is too large.
pub(crate) fn check_template(template: &str, limits: FormulaLimits) -> Result<(), FormulaError> {
    let mut wrong = None;
    let read = fill(template, usize::MAX, |slot| {
        if wrong.is_none() {
            wrong = match slot {
                Slot::Path(path) => limits.passed_by(path).map(FormulaError::too_long),
                Slot::Call(call) => Formula::parse_within(call.text(), limits).err(),
            };
        }
        Ok(Cow::Borrowed(""))
    });
    debug_assert!(read.is_ok(), "nothing in it fails");
    wrong.map_or(Ok(()), Err)
}

/// The path of `path}...`, and the text after the brace.
fn path_at_start(text: &str) -> Option<(Slot<'_>, &str)> {
    let end = text.find(|sign: char| matches!(sign, '{' | '}') || sign.is_whitespace())?;
    let path = text.get(..end)?;
    let after = text.get(end..)?.strip_prefix('}')?;
    let mut segments = path.split('.');
    let first = segments.next()?;
    let is_path = is_name(first) && segments.all(|segment| !segment.is_empty());
    is_path.then_some((Slot::Path(path), after))
}

/// The call of `Name(...)}...` or `Name(...).field}...`, and the text after the brace. Only a formula that can be read is a call, so other text stays.
fn call_at_start(text: &str) -> Option<(Slot<'_>, &str)> {
    let end = text.len().min(LONGEST_CALL);
    let near = text.get(..text.floor_char_boundary(end))?;
    near.split_once('(').filter(|(name, _)| is_name(name))?;
    let mut ends = near.match_indices('}').take(MOST_ENDS);
    ends.find_map(|(end, _)| {
        let formula = Formula::parse(text.get(..end)?).ok()?;
        Some((Slot::Call(Box::new(formula)), text.get(end + 1..)?))
    })
}

fn is_name(text: &str) -> bool {
    let mut signs = text.chars();
    signs.next().is_some_and(|sign| sign.is_ascii_alphabetic())
        && signs.all(|sign| sign.is_ascii_alphanumeric() || sign == '_')
}
