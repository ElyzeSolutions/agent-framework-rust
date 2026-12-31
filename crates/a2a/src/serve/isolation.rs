//! Keeps the ids of callers apart.

/// The text between a caller and an id.
const MARK: &str = "::";

/// The start of each id of a caller. Two callers never have the same start, and no start is the start of another one.
pub(super) fn prefix(caller: &str) -> String {
    let escaped = caller.replace('\\', "\\\\").replace(':', "\\:");
    escaped + MARK
}

/// The id in the space of a caller.
pub(super) fn scoped(id: &str, caller: Option<&str>) -> String {
    caller.map_or_else(String::new, prefix) + id
}
