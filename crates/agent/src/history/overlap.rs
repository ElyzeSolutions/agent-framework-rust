//! Finds the messages that a store has already.

use agent_framework_core::types::{Message, Role};
use serde_json::Value;

use super::is_excluded;
use super::stored_calls::Stored;

/// What makes two messages the same one.
#[derive(PartialEq)]
enum Identity<'a> {
    Id(&'a str),
    Contents(&'a Role, Value),
}

/// The id. An empty one says nothing.
pub(super) fn id_of(message: &Message) -> Option<&str> {
    message.message_id.as_deref().filter(|id| !id.is_empty())
}

impl<'a> Identity<'a> {
    fn of(message: &'a Message) -> Self {
        id_of(message).map_or_else(|| Self::by_contents(message), Self::Id)
    }

    /// The JSON counts, so a message is the same before and after a store wrote it.
    fn by_contents(message: &'a Message) -> Self {
        let contents = serde_json::to_value(&message.contents);
        let contents = contents.unwrap_or_else(|_| format!("{:?}", message.contents).into());
        Self::Contents(&message.role, contents)
    }
}

/// The incoming messages that come after the ones that are stored.
///
/// A caller can send old messages again: the whole conversation, or its end. A store calls this before it saves, so nothing is saved
/// twice. Two messages are the same when their ids are equal, or without an id their role and contents.
///
/// A person can say "yes" two times. So one single message of a person without an id is no proof, and it is saved again.
///
/// The answer of a store can get lost: then it has the messages of a run, and the next run brings the first ones of them again. The
/// framework id of a call shows it, when the messages before the call are the stored ones too.
///
/// It looks only at the end of the stored messages: a long history does not make a save slower.
#[must_use]
pub fn new_messages<'a>(stored: &[Message], incoming: &'a [Message]) -> &'a [Message] {
    let end = stored.len().saturating_sub(2 * incoming.len() + 1);
    let end = stored.get(end..).unwrap_or_default();
    let incoming = Stored::of(end).behind(incoming);
    after_the_end(stored.iter().rev(), incoming)
}

/// The same as [`new_messages`] for a store that does not load the messages that compaction took out.
///
/// A caller sends back what it knows: the messages that it loaded, or all of them. So both count.
pub(super) fn new_messages_of_visible<'a>(
    stored: &[Message],
    incoming: &'a [Message],
) -> &'a [Message] {
    let visible = stored.iter().rev().filter(|message| !is_excluded(message));
    let of_visible = after_the_end(visible, incoming);
    let of_all = new_messages(stored, incoming);
    if of_visible.len() < of_all.len() {
        of_visible
    } else {
        of_all
    }
}

/// The incoming messages after the stored ones. `newest_first` gives the stored ones, the last one first.
fn after_the_end<'a, 'b>(
    newest_first: impl Iterator<Item = &'b Message>,
    incoming: &'a [Message],
) -> &'a [Message] {
    let after = |count: usize| incoming.get(count..).unwrap_or_default();
    // One more than the caller has is enough to see that the history is longer.
    let mut end: Vec<_> = newest_first.take(incoming.len() + 1).collect();
    let is_whole = end.len() <= incoming.len();
    end.truncate(incoming.len());
    let Some(last) = end.first() else {
        return incoming;
    };
    let is_no_proof = last.role == Role::USER && id_of(last).is_none();
    let shared = end.len();
    let end: Vec<_> = end.into_iter().rev().map(Identity::of).collect();
    let new: Vec<_> = incoming.iter().map(Identity::of).collect();

    // All stored messages in one block. New context can be before them.
    if is_whole
        && let Some(start) = find(&end, &new)
        && !(start == 0 && shared == 1 && is_no_proof)
    {
        return after(start + shared);
    }
    // The last stored messages are the first new ones.
    match Search::new(&new).run(&end).last() {
        Some(1) if is_no_proof => incoming,
        Some(overlap) => after(overlap),
        None => incoming,
    }
}

/// The first place of a block in a list.
fn find<T: PartialEq>(block: &[T], list: &[T]) -> Option<usize> {
    let end = Search::new(block)
        .run(list)
        .position(|found| found == block.len())?;
    Some(end + 1 - block.len())
}

/// The search of Knuth, Morris and Pratt. It looks at each item about two times, also when many messages are equal.
struct Search<'a, T> {
    block: &'a [T],
    /// For each length of a start of the block, less one: the longest shorter start that is also its end.
    shorter: Vec<usize>,
}

impl<'a, T: PartialEq> Search<'a, T> {
    fn new(block: &'a [T]) -> Self {
        let mut search = Self {
            block,
            shorter: Vec::with_capacity(block.len()),
        };
        search.shorter.extend(block.first().map(|_| 0));
        let mut found = 0;
        for item in block.iter().skip(1) {
            found = search.next(found, item);
            search.shorter.push(found);
        }
        search
    }

    /// After each item of the list: how many items at the start of the block are the last items of the list so far.
    fn run<'b>(&'b self, list: &'b [T]) -> impl Iterator<Item = usize> + 'b {
        list.iter().scan(0, |found, item| {
            *found = self.next(*found, item);
            Some(*found)
        })
    }

    fn next(&self, mut found: usize, item: &T) -> usize {
        loop {
            if self.block.get(found) == Some(item) {
                return found + 1;
            }
            let Some(before) = found.checked_sub(1) else {
                return 0;
            };
            found = self.shorter.get(before).copied().unwrap_or_default();
        }
    }
}
