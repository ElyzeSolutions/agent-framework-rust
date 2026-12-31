//! The messages of a run: the history, what a failed run left, and the input.

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{Session, Turn};
use agent_framework_engine::RunInput;

use crate::{Providers, new_messages};

/// Reads what failed runs left in the session. Without a session nothing can be left.
pub(super) fn read(session: Option<&Session>, messages: Vec<Message>) -> Result<RunInput> {
    match session {
        Some(session) => RunInput::read(session, messages),
        None => Ok(RunInput {
            new: messages,
            ..RunInput::default()
        }),
    }
}

/// The list for the loop, after the providers worked. They all see it before the loop starts. What a failed run left stands before the
/// input, and it goes to the input of the turn too, because a history has to save it. The number says how many messages of the input it
/// is.
pub(super) fn conversation(
    providers: &Providers,
    turn: &mut Turn,
    start: &mut RunInput,
) -> Result<(MessageList, usize)> {
    let mut list = providers.transcript(turn).for_call();
    let left = if start.left.is_empty() {
        0
    } else {
        add_left(&mut list, providers, turn, start)
    };
    providers.context_ready(turn, &list)?;
    Ok((list, left))
}

/// Gives the number of messages that no history has.
fn add_left(
    list: &mut MessageList,
    providers: &Providers,
    turn: &mut Turn,
    start: &mut RunInput,
) -> usize {
    let is_history = |id: &str| providers.histories().any(|known| known.store.id() == id);
    let loaded = turn.context().iter().filter(|(id, _)| is_history(id));
    let loaded: Vec<Message> = loaded.flat_map(|(_, messages)| messages.clone()).collect();
    start.left = new_messages(&loaded, &start.left).to_vec();
    let entries = list.entries_mut();
    let place = entries.len().saturating_sub(turn.input.len());
    entries.splice(place..place, start.entries_left());
    let left = start.left.len();
    turn.input.splice(0..0, std::mem::take(&mut start.left));
    left
}
