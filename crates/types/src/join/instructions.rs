//! Instructions as messages.

use crate::{Content, Message, Role};

/// Puts instructions before the messages, one message for each.
///
/// Blank instructions are left out. Several layers can add the same instructions, so the ones that the messages begin with already
/// are not added again. The rest comes directly after them, so the order of the instructions stays.
#[must_use]
pub fn prepend_instructions<T: Into<String>>(
    mut messages: Vec<Message>,
    instructions: impl IntoIterator<Item = T>,
    role: &Role,
) -> Vec<Message> {
    let texts = instructions.into_iter().map(Into::into);
    let mut texts = texts
        .filter(|text: &String| !text.trim().is_empty())
        .peekable();
    let mut place = 0;
    while let Some(message) = messages.get(place)
        && message.role == *role
        && texts.next_if(|text| *text == message.text()).is_some()
    {
        place += 1;
    }
    let missing = texts.map(|text| Message::new(role.clone(), vec![Content::text(text)]));
    drop(messages.splice(place..place, missing));
    messages
}
