//! Token counts.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

use super::super::check::check_counter;
use super::super::json::object;

const NAMES: [(&str, &str); 3] = [
    ("input_token_count", "inputTokenCount"),
    ("output_token_count", "outputTokenCount"),
    ("total_token_count", "totalTokenCount"),
];

/// Counts that nobody measured, and counts of one provider, go into the open part.
pub(crate) fn usage_to_shared(usage: &Value) -> Result<Value> {
    let (mut target, mut extra) = (JsonMap::new(), JsonMap::new());
    for (key, value) in object(usage, "usage")? {
        match NAMES.iter().find(|(core, _)| core == key) {
            Some((_, shared)) if !value.is_null() => {
                let count = check_counter(value, "usage count", 0)?;
                target.insert((*shared).to_owned(), count.into());
            }
            _ => {
                extra.insert(key.clone(), value.clone());
            }
        }
    }
    if !extra.is_empty() {
        target.insert("extensionData".to_owned(), extra.into());
    }
    Ok(target.into())
}

/// A count with a shared name wins over one in the open part.
pub(crate) fn usage_to_core(usage: &Value) -> Result<Value> {
    let usage = object(usage, "usage")?;
    let extra = usage.get("extensionData").and_then(Value::as_object);
    let mut target = extra.cloned().unwrap_or_default();
    for (core, shared) in NAMES {
        if let Some(count) = usage.get(shared) {
            // A number such as `2.0` is a whole number, and the framework reads only the other form.
            let count = check_counter(count, "usage count", 0)?;
            target.insert(core.to_owned(), count.into());
        }
    }
    Ok(target.into())
}
