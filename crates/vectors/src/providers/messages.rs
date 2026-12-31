//! Which messages a provider reads.

use std::sync::Arc;

use agent_framework_types::Message;

/// Says if a provider reads a message.
pub(super) type MessageFilter = Arc<dyn Fn(&Message) -> bool + Send + Sync>;

/// The messages with the ones of other providers, as [`Turn`](agent_framework_core::Turn) keeps them.
type Context = [(Arc<str>, Vec<Message>)];

/// The mark on a message that a provider added.
const ATTRIBUTION: &str = "_attribution";

/// The messages of a request that the provider reads, the ones of other providers first.
///
/// Without a filter it reads only the new messages of the caller. A message that another provider wrote is not new knowledge.
pub(super) fn chosen<'a>(
    filter: Option<&MessageFilter>,
    context: &'a Context,
    input: &'a [Message],
) -> Vec<&'a Message> {
    let is_chosen = |message: &&Message| match filter {
        Some(filter) => filter(message),
        None => !message.additional_properties.contains_key(ATTRIBUTION),
    };
    let context = context.iter().flat_map(|(_, messages)| messages);
    context.chain(input).filter(is_chosen).collect()
}

/// The text of a message. `None` when there is nothing to read in it.
pub(super) fn text_of(message: &Message) -> Option<String> {
    let text = message.text();
    (!text.trim().is_empty()).then_some(text)
}
