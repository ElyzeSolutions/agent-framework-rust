use std::borrow::Cow;
use std::sync::Arc;

use agent_framework_types::{ContentKind, OpenCalls};

use crate::Entry;

/// Gives each call that waits for its result an id of its own, for a service that finds the call of a result only by this id.
///
/// A provider can use a `call_id` again while the first call is still open. Then the later call gets another `call_id`, and its result
/// gets the same one. A call that the service ran keeps its id. Without such calls the entries come back as they are.
#[must_use]
pub fn unique_call_ids(entries: &[Entry]) -> Cow<'_, [Entry]> {
    let mut open = OpenCalls::default();
    let mut changes = Vec::new();
    let seen = entries.iter().enumerate();
    for (place, entry) in seen.filter(|(_, entry)| !entry.is_excluded()) {
        for (index, content) in entry.message.contents.iter().enumerate() {
            let (known, unique) = match &content.kind {
                ContentKind::FunctionCall(call) if !call.hosted && !call.informational_only => {
                    (&call.call_id, open.open(call, ()))
                }
                ContentKind::FunctionResult(result) => match open.close(result) {
                    Some((unique, ())) => (&result.call_id, unique),
                    None => continue,
                },
                _ => continue,
            };
            // A call without an id has no result that a service could find.
            if !known.is_empty() && *known != unique {
                changes.push((place, index, unique));
            }
        }
    }
    if changes.is_empty() {
        return Cow::Borrowed(entries);
    }
    let mut entries = entries.to_vec();
    for (place, index, unique) in changes {
        let entry = entries.get_mut(place);
        let message = entry.map(|entry| Arc::make_mut(&mut entry.message));
        let content = message.and_then(|message| message.contents.get_mut(index));
        match content.map(|content| &mut content.kind) {
            Some(ContentKind::FunctionCall(call)) => call.call_id = unique,
            Some(ContentKind::FunctionResult(result)) => result.call_id = unique,
            _ => {}
        }
    }
    Cow::Owned(entries)
}
