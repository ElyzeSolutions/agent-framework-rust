//! `pre_model_call`: the messages that go to the model.

use agent_framework_core::types::Error;
use agent_framework_transcript::{Entry, MessageList, Origin};
use serde_json::Value;

use super::messages::{Step, change, steps};

/// Writes what a hook made of the messages, for this call only. Messages that compaction hides stay where they are.
pub(crate) fn write_request(
    messages: &mut MessageList,
    before: &[Value],
    after: &Value,
) -> Result<(), Error> {
    let steps = steps(before, after, "pre_model_call")?;
    let mut is_kept = vec![false; before.len()];
    for step in &steps {
        if let Step::Keep(place) | Step::Change(place, _) = step
            && let Some(is_kept) = is_kept.get_mut(*place)
        {
            *is_kept = true;
        }
    }
    let mut is_kept = is_kept.into_iter();
    messages.retain(|entry| entry.is_excluded() || is_kept.next().unwrap_or(true));

    let old = std::mem::take(messages.entries_mut());
    let mut old = old.into_iter().peekable();
    let mut new = Vec::with_capacity(old.len());
    for step in steps {
        while let Some(hidden) = old.next_if(Entry::is_excluded) {
            new.push(hidden);
        }
        let contents = match step {
            Step::Add(message) => {
                new.push(Entry::new(message, Origin::ThisCall));
                continue;
            }
            Step::Keep(_) => None,
            Step::Change(_, contents) => Some(contents),
        };
        // The places of the steps go up, so the next visible entry is the one of this step.
        new.extend(old.next());
        if let Some(contents) = contents {
            let last = new.len().saturating_sub(1);
            *messages.entries_mut() = std::mem::take(&mut new);
            messages.change(last, |message| change(message, contents));
            new = std::mem::take(messages.entries_mut());
        }
    }
    new.extend(old);
    *messages.entries_mut() = new;
    Ok(())
}
