//! The size of groups, and what they stand for.

use agent_framework_core::transcript::GroupKind;
use agent_framework_core::types::{Message, Role};
use serde_json::Value;

use crate::bytes::message_bytes;
use crate::groups::{GroupRef, Groups};
use crate::tally::is_in_turn;

/// The mark that .NET writes on a summary. A stored conversation of a .NET program has it.
const IS_SUMMARY: &str = "_is_summary";

impl GroupRef<'_> {
    /// The bytes of all its messages, also the hidden ones: texts in UTF-8, and files with their real size.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.messages().map(message_bytes).sum()
    }

    /// The tokens of all its messages, also the hidden ones, as far as they are counted.
    #[must_use]
    pub fn tokens(&self) -> u64 {
        let marks = self
            .entries()
            .filter_map(|entry| entry.marks.group.as_ref());
        marks.filter_map(|mark| mark.token_count).sum()
    }

    /// True for a summary of earlier messages: of this framework, or of the one for .NET.
    #[must_use]
    pub fn is_summary(&self) -> bool {
        self.kind() == GroupKind::AssistantText
            && self.entries().any(|entry| {
                let mark = entry.marks.group.as_ref();
                mark.is_some_and(|mark| !mark.summary_of_messages.is_empty())
                    || has_summary_mark(&entry.message)
            })
    }
}

fn has_summary_mark(message: &Message) -> bool {
    message.role == Role::ASSISTANT
        && message.additional_properties.get(IS_SUMMARY) == Some(&Value::Bool(true))
}

impl Groups<'_> {
    /// The bytes of all messages, also the hidden ones. This reads the whole list.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.iter().map(|group| group.bytes()).sum()
    }

    /// The bytes that the model sees. This reads the whole list.
    #[must_use]
    pub fn visible_bytes(&self) -> u64 {
        self.visible().map(|group| group.bytes()).sum()
    }

    /// The tokens of all messages, also the hidden ones, as far as they are counted. This reads the whole list.
    #[must_use]
    pub fn tokens(&self) -> u64 {
        self.iter().map(|group| group.tokens()).sum()
    }

    /// The number of turns, also the hidden ones. Instructions, and what comes before the first message of a person, are in no turn.
    #[must_use]
    pub fn turns(&self) -> usize {
        let turns = self
            .iter()
            .filter(|group| is_in_turn(group.kind(), group.turn()))
            .map(|group| group.turn());
        turns.collect::<std::collections::HashSet<_>>().len()
    }

    /// The groups of one turn in order, also the hidden ones. Instructions are in no turn.
    pub fn of_turn(&self, turn: usize) -> impl Iterator<Item = GroupRef<'_>> {
        self.iter()
            .filter(move |group| group.turn() == turn && group.kind() != GroupKind::System)
    }
}
