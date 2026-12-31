//! The form of messages and answers that Python, .NET and this version share.
//!
//! A field of the framework without a place in the shared form goes into `pythonCoreFields`, and a content that the shared form
//! does not know goes into `unknown`. Both have the profile of the Python version, so both languages read them.

mod content;
mod message;
mod response;
mod usage;

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

pub(crate) use content::{Owner, content_to_core, content_to_shared};
pub(crate) use message::{message_to_core, message_to_shared, messages_to_core};
pub use response::StoredResponse;
pub(crate) use usage::{usage_to_core, usage_to_shared};

use super::json::object;
use crate::invalid;

/// A name in the framework and its name in the shared form.
type Names = [(&'static str, &'static str)];

const EXTRA: &str = "pythonCoreFields";
const EXTRA_PROFILE: &str = "agent-framework-python.core-fields";

/// True when the value is a profile with this name that we can read. Another one is data of another program.
pub(crate) fn has_profile(value: Option<&Value>, name: &str) -> bool {
    value.is_some_and(|value| value["profile"] == name && value["version"] == 1)
}

/// Gives the known fields their shared names, and puts all others into the profile.
fn pack(source: JsonMap, names: &Names) -> JsonMap {
    let (mut target, mut extra) = (JsonMap::new(), JsonMap::new());
    for (key, value) in source {
        match names.iter().find(|(core, _)| *core == key) {
            Some((_, shared)) => target.insert((*shared).to_owned(), value),
            None if key == "type" => None,
            None => extra.insert(key, value),
        };
    }
    if !extra.is_empty() {
        let profile = json!({"profile": EXTRA_PROFILE, "version": 1, "fields": extra});
        target.insert(EXTRA.to_owned(), profile);
    }
    target
}

/// The way back of [`pack`]. Unknown fields of the shared form are left out here; the saved JSON keeps them.
fn unpack(source: &JsonMap, names: &Names) -> Result<JsonMap> {
    let mut target = JsonMap::new();
    if let Some(profile) = source.get(EXTRA)
        && has_profile(Some(profile), EXTRA_PROFILE)
    {
        let extra = object(&profile["fields"], "pythonCoreFields.fields")?;
        let is_known = |key: &String| {
            names.iter().any(|(core, _)| core == key)
                || matches!(
                    key.as_str(),
                    "type" | "raw_representation" | "response_format"
                )
        };
        // Otherwise a field that nobody looks at could change what a message says.
        if extra.keys().any(is_known) {
            return Err(invalid("Core field metadata cannot override known fields."));
        }
        target.clone_from(extra);
    }
    for (core, shared) in names {
        if let Some(value) = source.get(*shared) {
            target.insert((*core).to_owned(), value.clone());
        }
    }
    Ok(target)
}
