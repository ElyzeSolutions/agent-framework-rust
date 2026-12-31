//! Which skills the model can read in a request.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Content, Message};

use crate::provider::{LOAD_SKILL, SKILL_CONTEXT_NAME};
use crate::skill::is_same_name;

/// The names of the skills whose instructions are in these messages, in the order of their first load.
///
/// Give only messages that the model sees, for example [`MessageList::visible`]. A resource of a skill does not count: the model can
/// have it without the instructions.
///
/// [`MessageList::visible`]: agent_framework_core::transcript::MessageList::visible
pub fn loaded_skills<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<String> {
    // A provider can use an id again, so the newest call with the id counts.
    let mut loads = HashSet::new();
    // Also in one answer. There the framework id says which call it is.
    let mut own: HashMap<&str, bool> = HashMap::new();
    let mut names: Vec<String> = Vec::new();
    for content in messages.into_iter().flat_map(|message| &message.contents) {
        if let Some(call) = content.as_function_call() {
            let is_load = call.name == LOAD_SKILL;
            own.extend(call.id.as_deref().map(|id| (id, is_load)));
            if is_load {
                loads.insert(call.call_id.as_str());
            } else {
                loads.remove(call.call_id.as_str());
            }
        } else if let Some(result) = content.as_function_result()
            && result
                .id
                .as_deref()
                .and_then(|id| own.get(id).copied())
                .unwrap_or_else(|| loads.contains(result.call_id.as_str()))
            && let Some(name) = skill_of(content)
            && !is_in(&names, name)
        {
            names.push(name.to_owned());
        }
    }
    names
}

/// The skill whose text is in this result. An error has none.
pub(crate) fn skill_of(result: &Content) -> Option<&str> {
    if result.as_function_result()?.exception.is_some() {
        return None;
    }
    let name = result.additional_properties.get(SKILL_CONTEXT_NAME)?;
    name.as_str().filter(|name| !name.is_empty())
}

pub(crate) fn is_in(names: &[String], name: &str) -> bool {
    names.iter().any(|known| is_same_name(known, name))
}
