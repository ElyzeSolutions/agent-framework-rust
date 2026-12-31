//! The messages of a run: the history, what a failed run left, and the input.

use std::collections::HashSet;

use agent_framework_core::transcript::{Entry, MessageList, Origin};
use agent_framework_core::types::{Message, Result, Role};
use agent_framework_core::{Session, Turn};
use agent_framework_engine::RunInput;

use crate::history::Stored;
use crate::{Providers, new_messages};

/// Reads what failed runs left in the session. Without a session nothing can be left.
pub(super) fn read(
    providers: &Providers,
    session: Option<&Session>,
    messages: Vec<Message>,
) -> Result<RunInput> {
    match session {
        Some(session) => RunInput::read_behind(session, providers.waiting_input(), messages),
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
        add_left(&mut list, providers, turn, start)?
    };
    providers.context_ready(turn, &list)?;
    Ok((list, left))
}

/// The messages without the ids that only they have. A store can give an id to a message that had none, and it is the same message.
fn with_shared_ids(messages: &[Message], others: &[Message]) -> Vec<Message> {
    let ids: HashSet<_> = others
        .iter()
        .filter_map(|one| one.message_id.as_deref())
        .collect();
    let mut messages = messages.to_vec();
    for message in &mut messages {
        let is_shared = |id: &mut String| ids.contains(id.as_str());
        message.message_id.take_if(|id| !is_shared(id));
    }
    messages
}

/// A history can have a part of these messages, or all of them with the answer behind them: a save can work and say that it failed.
/// It gives the number of messages that no history has.
fn add_left(
    list: &mut MessageList,
    providers: &Providers,
    turn: &mut Turn,
    start: &mut RunInput,
) -> Result<usize> {
    let is_history = |id: &str| providers.histories().any(|known| known.store.id() == id);
    let loaded = turn.context().iter().filter(|(id, _)| is_history(id));
    let loaded: Vec<Message> = loaded.flat_map(|(_, messages)| messages.clone()).collect();
    let loaded = with_shared_ids(&loaded, &start.left);
    let stored = Stored::of(&loaded);
    let is_stored = |message: &Message| stored.has_results(message);
    start.forget_stored(&turn.session, providers.waiting_input(), is_stored)?;
    let left = new_messages(&loaded, stored.behind(&start.left)).iter();
    let left = left.filter(|message| !stored.has_calls(message));
    start.left = left.cloned().collect();
    let has_answer = loaded
        .last()
        .is_some_and(|last| last.role == Role::ASSISTANT);
    if start.left.is_empty() && turn.input.is_empty() && has_answer {
        // The history has the whole run, so the caller asks again.
        turn.input = std::mem::take(&mut start.again);
        let input = turn.input.iter().cloned();
        let input = input.map(|message| Entry::new(message, Origin::Input));
        list.entries_mut().extend(input);
    }
    let entries = list.entries_mut();
    let place = entries.len().saturating_sub(turn.input.len());
    entries.splice(place..place, start.entries_left());
    let left = start.left.len();
    turn.input.splice(0..0, std::mem::take(&mut start.left));
    Ok(left)
}
