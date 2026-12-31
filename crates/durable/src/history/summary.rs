//! Links between a summary and the messages that it replaces.

use std::collections::HashMap;

use agent_framework_core::types::{JsonMap, Message, Result};
use serde_json::Value;

use crate::invalid;

const GROUP: &str = "_group";
const COVERS: &str = "_summary_of_message_ids";
const COVERED_BY: &str = "_summarized_by_summary_id";

/// The ids of the messages that a summary replaces. `None`: the message is no summary.
///
/// # Errors
///
/// A link is no id.
pub(super) fn covered(message: &Message) -> Result<Option<Vec<&str>>> {
    let properties = &message.additional_properties;
    let of_group = properties.get(GROUP).and_then(|group| group.get(COVERS));
    let links = of_group
        .filter(|links| !links.is_null())
        .or_else(|| properties.get(COVERS));
    let Some(links) = links.and_then(Value::as_array) else {
        return Ok(None);
    };
    let links: Option<Vec<_>> = links.iter().map(Value::as_str).collect();
    let links =
        links.ok_or_else(|| invalid("Summary links must contain only string message IDs."))?;
    Ok(Some(links))
}

/// The summary got another name, so its group does too.
pub(super) fn rename_group(properties: &mut JsonMap, id: &str) {
    if let Some(group) = properties.get_mut(GROUP).and_then(Value::as_object_mut) {
        group.insert("id".to_owned(), format!("group_{id}").into());
    }
}

/// Names the summary of a message by its new id. `renamed` has for each replaced message the old and the new id of its summary.
pub(super) fn relink(properties: &mut JsonMap, renamed: &HashMap<String, String>) {
    let new = |link: Option<&Value>| {
        let id = link.and_then(Value::as_str)?;
        renamed.get(id).map(String::as_str)
    };
    if let Some(group) = properties.get_mut(GROUP).and_then(Value::as_object_mut)
        && let Some(id) = new(group.get(COVERED_BY))
    {
        group.insert(COVERED_BY.to_owned(), id.into());
    }
    if let Some(id) = new(properties.get(COVERED_BY)) {
        properties.insert(COVERED_BY.to_owned(), id.into());
    }
}
