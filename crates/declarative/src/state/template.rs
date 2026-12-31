//! Values in a text: `Hello {Local.name}`.

use std::borrow::Cow;

/// Puts a value at the place of each `{Path.of.a.value}`. Other braces stay as they are, and a value is never read as a template.
///
/// None: the text gets longer than `limit`. A short template can name a long value many times.
pub(super) fn fill<'v>(
    template: &str,
    limit: usize,
    mut value: impl FnMut(&str) -> Cow<'v, str>,
) -> Option<String> {
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        text.push_str(before);
        if let Some((path, after)) = path_at_start(after) {
            text.push_str(&value(path));
            if text.len() > limit {
                return None;
            }
            rest = after;
        } else {
            text.push('{');
            rest = after;
        }
    }
    text.push_str(rest);
    Some(text)
}

/// The path of `path}...`, and the text after the brace.
fn path_at_start(text: &str) -> Option<(&str, &str)> {
    let end = text.find(|sign: char| matches!(sign, '{' | '}') || sign.is_whitespace())?;
    let path = text.get(..end)?;
    let after = text.get(end..)?.strip_prefix('}')?;
    let mut segments = path.split('.');
    let first = segments.next()?;
    let is_name = first.starts_with(|sign: char| sign.is_ascii_alphabetic())
        && first
            .chars()
            .all(|sign| sign.is_ascii_alphanumeric() || sign == '_');
    (is_name && segments.all(|segment| !segment.is_empty())).then_some((path, after))
}
