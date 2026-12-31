//! From which conversations the text of a summary comes.

use std::collections::HashSet;

use agent_framework_core::types::{JsonMap, Message};
use serde_json::Value;

pub(crate) const ATTRIBUTION: &str = "_attribution";
const ORIGINS: &str = "origin_session_ids";

/// Gives a summary the conversations of all its sources, in the order in which they come first.
pub(crate) fn with_origins<'a>(
    summary: Message,
    sources: impl Iterator<Item = &'a Message>,
) -> Message {
    let mut known = HashSet::new();
    let origins: Vec<_> = sources
        .filter_map(|source| {
            let attribution = source.additional_properties.get(ATTRIBUTION)?;
            attribution.get(ORIGINS)?.as_array()
        })
        .flatten()
        .filter_map(Value::as_str)
        .filter(|origin| known.insert(*origin))
        .map(Value::from)
        .collect();
    if origins.is_empty() {
        return summary;
    }
    let attribution = JsonMap::from_iter([(ORIGINS.to_owned(), Value::Array(origins))]);
    summary.with_property(ATTRIBUTION, attribution)
}
