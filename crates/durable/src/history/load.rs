//! From the state to the messages for the model.

use agent_framework_core::types::{Content, ContentKind, Message, Result};

use super::places::{Names, Placed, placed};
use super::{LOADED, clean};
use crate::retention::calls;
use crate::state::SessionState;

/// The conversation for the next model call. The messages have marks for [`save`](super::save).
///
/// Failed turns are left out. So is reasoning, because many services refuse old reasoning. Only a message with a call that has no
/// result yet keeps it: the service wants it back together with the result.
///
/// # Errors
///
/// A message has no form that this program can read.
pub fn load(state: &SessionState) -> Result<Vec<Message>> {
    let mut names = Names::of(state.entries());
    let placed = placed(state.entries(), &mut names)?;
    Ok(views(&placed)?.into_iter().flatten().collect())
}

/// What the model gets for each message. `None`: it has only reasoning.
pub(super) fn views(placed: &[Placed<'_>]) -> Result<Vec<Option<Message>>> {
    let messages = placed.iter().map(|one| one.message.message());
    let messages: Vec<Message> = messages.collect::<Result<_>>()?;
    let all: Vec<_> = messages.iter().collect();
    let open = calls(&all).open;
    let views = messages.into_iter().zip(placed).enumerate();
    let views = views.map(|(number, (mut message, one))| {
        if !open.contains(&number) {
            message.contents.retain(|content| !is_reasoning(content));
        }
        if message.contents.is_empty() {
            return None;
        }
        clean(&mut message);
        // Compaction names messages by their ids, so each one needs its own.
        message.message_id = Some(one.id.clone());
        let properties = &mut message.additional_properties;
        properties.insert(LOADED.to_owned(), one.id.as_str().into());
        Some(message)
    });
    Ok(views.collect())
}

fn is_reasoning(content: &Content) -> bool {
    matches!(content.kind, ContentKind::Reasoning(_))
}
