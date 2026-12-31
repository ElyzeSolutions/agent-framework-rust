//! Paths in the state: `Local.order.id`, `Workflow.Outputs.answer`.

use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::value::{Record, Value};

/// The names that always exist. Each other first name is a scope of the author, which is kept in `Custom`.
pub(super) const SCOPES: [&str; 4] = ["Local", "System", "Agent", "Conversation"];

pub(super) fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}

/// The way from the root of the data to a value. No segment is empty.
///
/// # Errors
///
/// A segment is empty.
pub(super) fn segments(path: &str) -> Result<Vec<&str>> {
    let mut segments: Vec<_> = path.split('.').collect();
    if segments.iter().any(|segment| segment.is_empty()) {
        let message = format!("Invalid path '{path}': empty segments are not allowed");
        return Err(invalid(message));
    }
    if let Some(first) = segments.first_mut()
        && *first == "Topic"
    {
        *first = "Local";
    }
    let is_custom = |first: &&str| *first != "Workflow" && !SCOPES.contains(first);
    if segments.first().is_some_and(is_custom) {
        segments.insert(0, "Custom");
    }
    Ok(segments)
}

/// The same way, for a value that an action may change.
///
/// # Errors
///
/// The path is wrong, only the program may change the value, or it is a whole scope.
pub(super) fn writable(path: &str) -> Result<Vec<&str>> {
    let segments = segments(path)?;
    let root = match segments.as_slice() {
        ["Workflow"] => {
            return Err(invalid(
                "Cannot set 'Workflow' directly; use 'Workflow.Outputs.*'",
            ));
        }
        ["Workflow", "Inputs", ..] => {
            return Err(invalid(
                "Cannot modify Workflow.Inputs - they are read-only",
            ));
        }
        ["Workflow", "Outputs", ..] | ["Custom", ..] => 2,
        ["Workflow", other, ..] => {
            return Err(invalid(format!("Unknown Workflow namespace: {other}")));
        }
        _ => 1,
    };
    if segments.len() == root {
        return Err(invalid(format!("Cannot replace entire namespace '{path}'")));
    }
    Ok(segments)
}

/// The value at the end of the way. Only a record has named values.
pub(super) fn find<'v>(data: &'v Record, segments: &[&str]) -> Option<&'v Value> {
    let (first, rest) = segments.split_first()?;
    rest.iter()
        .try_fold(data.get(first)?, |value, name| value.get(name))
}

/// The place at the end of the way, with a new record for each one that is not there.
///
/// # Errors
///
/// The way goes through a value that is no record.
pub(super) fn place<'v>(data: &'v mut Record, segments: &[&str]) -> Result<&'v mut Value> {
    let Some((last, way)) = segments.split_last() else {
        return Err(invalid("Invalid path '': empty segments are not allowed"));
    };
    let mut record = data;
    for name in way {
        let value = record.entry(name);
        if value.is_blank() {
            *value = Value::Record(Record::new());
        }
        let kind = value.kind();
        let Value::Record(next) = value else {
            return Err(blocked(name, kind));
        };
        record = next;
    }
    Ok(record.entry(last))
}

/// How many new names a write to this place makes.
///
/// # Errors
///
/// The way goes through a value that is no record.
pub(super) fn missing<'s>(data: &Record, segments: &'s [&'s str]) -> Result<&'s [&'s str]> {
    let mut record = data;
    for (index, name) in segments.iter().enumerate() {
        let is_last = index + 1 == segments.len();
        match record.get(name) {
            None => return Ok(segments.get(index..).unwrap_or_default()),
            Some(Value::Record(next)) if !is_last => record = next,
            Some(Value::Blank) if !is_last => {
                return Ok(segments.get(index + 1..).unwrap_or_default());
            }
            Some(value) if !is_last => return Err(blocked(name, value.kind())),
            Some(_) => {}
        }
    }
    Ok(&[])
}

fn blocked(name: &str, kind: &str) -> Error {
    invalid(format!(
        "Cannot set a value below '{name}', because it holds {kind}"
    ))
}
