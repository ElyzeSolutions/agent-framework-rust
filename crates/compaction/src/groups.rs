//! The groups of a list, as strategies see them.

use std::borrow::Cow;
use std::collections::HashMap;

use agent_framework_core::transcript::{
    Entry, GroupKind, GroupMark, MessageList, Origin, Tokenizer,
};
use agent_framework_core::types::Message;

use crate::annotate::{annotate, annotate_from};
use crate::ids::TakenIds;
use crate::links::has_open_call;
use crate::origins::with_origins;
use crate::tally::{Tally, Turns};
use crate::token_text::token_text;

/// The groups of a list in order. A strategy hides groups or puts a summary in their place; it can never cut one.
///
/// Each decision counts at once in [`visible_messages`](Self::visible_messages) and [`visible_tokens`](Self::visible_tokens).
pub struct Groups<'a> {
    list: &'a mut MessageList,
    tokenizer: Option<&'a dyn Tokenizer>,
    groups: Vec<Group>,
    visible_messages: usize,
    visible_tokens: u64,
    tally: Tally,
    summaries: Vec<(usize, Entry)>,
    /// The ids of all messages, also of those that middleware took out. It is made with the first summary.
    message_ids: Option<TakenIds>,
    is_changed: bool,
}

/// Why a group is hidden.
struct Reason(Cow<'static, str>);

struct Group {
    places: Vec<usize>,
    kind: GroupKind,
    turn: usize,
    visible: usize,
    is_pinned: bool,
}

/// One group of a list.
#[derive(Clone, Copy)]
pub struct GroupRef<'a> {
    list: &'a MessageList,
    group: &'a Group,
    index: usize,
}

impl<'a> Groups<'a> {
    /// Annotates the list and reads its groups. With a tokenizer, all messages have a count.
    pub fn of(list: &'a mut MessageList, tokenizer: Option<&'a dyn Tokenizer>) -> Self {
        annotate(list, tokenizer);
        let mut groups: Vec<Group> = Vec::new();
        let mut by_id: HashMap<&str, usize> = HashMap::new();
        let (mut visible_messages, mut visible_tokens) = (0, 0_u64);
        let mut turns = Turns::default();
        for (place, entry) in list.entries().iter().enumerate() {
            let Some(mark) = &entry.marks.group else {
                continue;
            };
            let index = *by_id.entry(&mark.id).or_insert_with(|| {
                groups.push(Group {
                    places: Vec::new(),
                    kind: mark.kind,
                    turn: turns.next(mark.kind, entry.marks.turn.as_deref()),
                    visible: 0,
                    is_pinned: false,
                });
                groups.len() - 1
            });
            let Some(group) = groups.get_mut(index) else {
                continue;
            };
            group.places.push(place);
            group.is_pinned |= entry.marks.pinned;
            if !entry.is_excluded() {
                group.visible += 1;
                visible_messages += 1;
                visible_tokens =
                    visible_tokens.saturating_add(mark.token_count.unwrap_or_default());
            }
        }
        let mut tally = Tally::default();
        for group in groups.iter().filter(|group| group.visible > 0) {
            tally.show(group.kind, group.turn);
        }
        Self {
            list,
            tokenizer,
            groups,
            visible_messages,
            visible_tokens,
            tally,
            summaries: Vec::new(),
            message_ids: None,
            is_changed: false,
        }
    }

    /// The number of groups, also the hidden ones.
    #[must_use]
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// True without any group.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// The group at `index`, in the order of the first messages.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<GroupRef<'_>> {
        let list = &*self.list;
        self.groups
            .get(index)
            .map(|group| GroupRef { list, group, index })
    }

    /// All groups, also the hidden ones.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = GroupRef<'_>> {
        let list = &*self.list;
        let groups = self.groups.iter().enumerate();
        groups.map(move |(index, group)| GroupRef { list, group, index })
    }

    /// The groups that the model sees.
    pub fn visible(&self) -> impl DoubleEndedIterator<Item = GroupRef<'_>> {
        self.iter().filter(GroupRef::is_visible)
    }

    /// The number of all messages, also the hidden ones.
    #[must_use]
    pub fn messages(&self) -> usize {
        self.list.len()
    }

    /// The number of messages that the model sees.
    #[must_use]
    pub fn visible_messages(&self) -> usize {
        self.visible_messages
    }

    /// The tokens that the model sees, as far as they are counted.
    #[must_use]
    pub fn visible_tokens(&self) -> u64 {
        self.visible_tokens
    }

    /// The number of groups that the model sees.
    #[must_use]
    pub fn visible_groups(&self) -> usize {
        self.tally.groups
    }

    /// The number of turns of which the model sees a group. Instructions are in no turn.
    #[must_use]
    pub fn visible_turns(&self) -> usize {
        self.tally.turns
    }

    /// The number of groups with calls of tools that the model sees.
    #[must_use]
    pub fn visible_tool_calls(&self) -> usize {
        self.tally.tool_calls
    }

    /// The group of the last message, also when it is hidden. A group with a late result can be older than others.
    #[must_use]
    pub fn newest(&self) -> Option<GroupRef<'_>> {
        self.iter()
            .max_by_key(|group| group.group.places.last().copied())
    }

    /// The group that must stay, so a request is never empty: the last visible one that is not `system`, else the last visible one.
    #[must_use]
    pub fn last_needed(&self) -> Option<usize> {
        let mut visible = self.visible().rev();
        let last = visible.next()?;
        let is_system = |group: &GroupRef<'_>| group.kind() == GroupKind::System;
        let needed = std::iter::once(last)
            .chain(visible)
            .find(|group| !is_system(group));
        Some(needed.unwrap_or(last).index)
    }

    /// Hides a group. The answer is true when the model saw it before. A group with a pinned message stays.
    pub fn exclude(&mut self, index: usize, reason: impl Into<Cow<'static, str>>) -> bool {
        let reason = Reason(reason.into());
        let is_free = |group: &&Group| group.visible > 0 && !group.is_pinned;
        let Some(group) = self.groups.get(index).filter(is_free) else {
            return false;
        };
        for place in group.places.clone() {
            self.hide(place, &reason);
        }
        self.hide_group(index);
        true
    }

    fn hide_group(&mut self, index: usize) {
        if let Some(group) = self.groups.get_mut(index)
            && group.visible > 0
        {
            group.visible = 0;
            self.tally.hide(group.kind, group.turn);
        }
    }

    fn hide(&mut self, place: usize, reason: &Reason) {
        let entry = self.list.entries_mut().get_mut(place);
        let Some(entry) = entry.filter(|entry| !entry.is_excluded()) else {
            return;
        };
        entry.marks.exclude(reason.0.clone());
        let tokens = entry
            .marks
            .group
            .as_ref()
            .and_then(|group| group.token_count);
        self.visible_messages = self.visible_messages.saturating_sub(1);
        self.visible_tokens = self
            .visible_tokens
            .saturating_sub(tokens.unwrap_or_default());
        self.is_changed = true;
    }

    /// Hides groups and puts an answer of the assistant before the first one. The summary and its sources know each other.
    ///
    /// The id gets a number at its end when another message has it already. The answer is the final id. A group with a pinned
    /// message stays, and the summary does not cover it.
    pub fn summarize(
        &mut self,
        groups: &[usize],
        id: impl Into<String>,
        text: impl Into<String>,
        reason: impl Into<Cow<'static, str>>,
    ) -> Option<String> {
        let summary = Message::assistant(text.into()).with_id(id);
        self.summarize_as(groups, summary, reason)
    }

    /// The same with a finished message.
    pub(crate) fn summarize_as(
        &mut self,
        groups: &[usize],
        summary: Message,
        reason: impl Into<Cow<'static, str>>,
    ) -> Option<String> {
        let groups = self.free(groups);
        let mut places = self.places(&groups);
        places.retain(|place| {
            !self
                .list
                .entries()
                .get(*place)
                .is_none_or(Entry::is_excluded)
        });
        self.cover(&groups, &places, summary, &Reason(reason.into()))
    }

    /// The same, but the summary also covers messages of the groups that were hidden before.
    pub(crate) fn summarize_all(
        &mut self,
        groups: &[usize],
        id: String,
        text: String,
        reason: &'static str,
    ) -> Option<String> {
        let groups = self.free(groups);
        let places = self.places(&groups);
        let summary = Message::assistant(text).with_id(id);
        self.cover(&groups, &places, summary, &Reason(Cow::Borrowed(reason)))
    }

    /// The groups without the pinned ones.
    fn free(&self, groups: &[usize]) -> Vec<usize> {
        let is_free = |index: &usize| {
            self.groups
                .get(*index)
                .is_some_and(|group| !group.is_pinned)
        };
        groups.iter().copied().filter(is_free).collect()
    }

    fn places(&self, groups: &[usize]) -> Vec<usize> {
        let groups = groups.iter().filter_map(|index| self.groups.get(*index));
        groups
            .flat_map(|group| group.places.iter().copied())
            .collect()
    }

    fn cover(
        &mut self,
        groups: &[usize],
        places: &[usize],
        summary: Message,
        reason: &Reason,
    ) -> Option<String> {
        places.first()?;
        let starts = groups
            .iter()
            .filter_map(|index| self.groups.get(*index)?.places.first());
        let first = *starts.min()?;
        let list = &*self.list;
        let ids = self.message_ids.get_or_insert_with(|| {
            let entries = list.entries().iter();
            entries
                .filter_map(|entry| entry.message.message_id.clone())
                .chain(list.removed_ids().map(str::to_owned))
                .collect()
        });
        let id = ids.take(summary.message_id.clone().unwrap_or_default());

        let sources: Vec<_> = places
            .iter()
            .filter_map(|place| list.entries().get(*place))
            .collect();
        let messages = || sources.iter().map(|entry| entry.message.as_ref());
        let mut mark = GroupMark::new("", GroupKind::AssistantText, 0, false);
        mark.summary_of_messages = messages()
            .filter_map(|message| message.message_id.clone())
            .collect();
        for group in sources
            .iter()
            .filter_map(|entry| entry.marks.group.as_ref())
        {
            // The messages of a group are side by side here, so looking at the last id is enough.
            if mark.summary_of_groups.last() != Some(&group.id) {
                mark.summary_of_groups.push(group.id.clone());
            }
        }
        let summary = summary.with_id(id.clone());
        let summary = with_origins(summary, messages());
        let tokens = self
            .tokenizer
            .map_or(0, |tokenizer| tokenizer.count(&token_text(&summary)));
        let mut entry = Entry::new(summary, Origin::ThisCall);
        entry.marks.group = Some(mark);
        self.summaries.push((first, entry));

        for place in places {
            self.hide(*place, reason);
            if let Some(entry) = self.list.entries_mut().get_mut(*place) {
                entry.marks.exclude(reason.0.clone());
                if let Some(group) = &mut entry.marks.group {
                    group.summarized_by = Some(id.clone());
                }
            }
        }
        let turn = groups.first().and_then(|index| self.groups.get(*index));
        let turn = turn.map_or(0, |group| group.turn);
        for index in groups {
            self.hide_group(*index);
        }
        self.tally.show(GroupKind::AssistantText, turn);
        self.visible_messages += 1;
        self.visible_tokens = self.visible_tokens.saturating_add(tokens);
        self.is_changed = true;
        Some(id)
    }

    /// Puts the summaries into the list. The answer is true when a decision changed what the model sees.
    #[must_use]
    pub fn finish(mut self) -> bool {
        let first = self.summaries.iter().map(|(place, _)| *place).min();
        if let Some(first) = first {
            insert_all(self.list.entries_mut(), std::mem::take(&mut self.summaries));
            annotate_from(self.list, first, self.tokenizer);
        }
        self.is_changed
    }
}

impl<'a> GroupRef<'a> {
    /// The place in [`Groups`].
    #[must_use]
    pub fn index(&self) -> usize {
        self.index
    }

    /// The id of the group.
    #[must_use]
    pub fn id(&self) -> &'a str {
        let first = self.entries().next();
        first
            .and_then(|entry| entry.marks.group.as_ref())
            .map_or("", |group| &group.id)
    }

    /// What the group is.
    #[must_use]
    pub fn kind(&self) -> GroupKind {
        self.group.kind
    }

    /// The number of the turn. A turn starts with a message of a person; turn 0 is all before the first one. When messages say their
    /// turn in their marks, that counts.
    #[must_use]
    pub fn turn(&self) -> usize {
        self.group.turn
    }

    /// True when a message of the group is pinned. No strategy can hide the group.
    #[must_use]
    pub fn is_pinned(&self) -> bool {
        self.group.is_pinned
    }

    /// True when the model sees a message of this group.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.group.visible > 0
    }

    /// The number of messages that the model sees.
    #[must_use]
    pub fn visible_messages(&self) -> usize {
        self.group.visible
    }

    /// The entries of the group in order.
    pub fn entries(&self) -> impl Iterator<Item = &'a Entry> + use<'a> {
        let entries = self.list.entries();
        self.group
            .places
            .iter()
            .filter_map(move |place| entries.get(*place))
    }

    /// The messages of the group in order, also the hidden ones.
    pub fn messages(&self) -> impl Iterator<Item = &'a Message> + use<'a> {
        self.entries().map(|entry| entry.message.as_ref())
    }

    /// True when the group waits: a call has no result, or a person did not answer yet.
    #[must_use]
    pub fn has_open_call(&self) -> bool {
        has_open_call(self.messages())
    }
}

/// Inserts all entries in one pass, each one before the entry that had its place.
pub(crate) fn insert_all(entries: &mut Vec<Entry>, mut new: Vec<(usize, Entry)>) {
    if new.is_empty() {
        return;
    }
    new.sort_by_key(|(place, _)| *place);
    let mut new = new.into_iter().peekable();
    let old = std::mem::take(entries);
    entries.reserve(old.len() + new.len());
    for (place, entry) in old.into_iter().enumerate() {
        while let Some((_, earlier)) = new.next_if(|(before, _)| *before <= place) {
            entries.push(earlier);
        }
        entries.push(entry);
    }
    entries.extend(new.map(|(_, entry)| entry));
}
