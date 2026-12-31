//! Values in a text: `Hello {Local.name}`.

/// Puts a value at the place of each `{Path.of.a.value}`. Other braces stay as they are, and a value is never read as a template.
pub(super) fn fill(template: &str, mut value: impl FnMut(&str) -> String) -> String {
    let mut text = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        text.push_str(before);
        if let Some((path, after)) = path_at_start(after) {
            text.push_str(&value(path));
            rest = after;
        } else {
            text.push('{');
            rest = after;
        }
    }
    text.push_str(rest);
    text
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
