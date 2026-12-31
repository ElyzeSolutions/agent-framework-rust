//! Writes the group of each message into its marks.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::transcript::{Entry, GroupMark, MessageList, Tokenizer};
use agent_framework_core::types::Message;

use crate::ids::{TakenIds, ensure_ids};
use crate::links::Links;
use crate::spans::{Piece, group_id, is_only_reasoning, pieces};
use crate::token_text::token_text;

/// Gives each message its group, and with a tokenizer its count.
///
/// Messages that have both already stay as they are, so a longer list costs only its new part.
pub fn annotate(list: &mut MessageList, tokenizer: Option<&dyn Tokenizer>) {
    let is_missing = |entry: &Entry| match &entry.marks.group {
        None => true,
        Some(group) => tokenizer.is_some() && group.token_count.is_none(),
    };
    let first = list.entries().iter().position(is_missing);
    if let Some(first) = first {
        annotate_from(list, first, tokenizer);
    }
}

/// Adds messages at the end and annotates only them and what belongs to them.
pub fn extend<M: Into<Arc<Message>>>(
    list: &mut MessageList,
    messages: impl IntoIterator<Item = M>,
    tokenizer: Option<&dyn Tokenizer>,
) {
    let first = list.len();
    for message in messages {
        list.push(message);
    }
    if first < list.len() {
        annotate_from(list, first, tokenizer);
    }
}

/// Annotates again from the message at `from`, for a program that changed messages behind it.
///
/// The real start can be earlier: the group before, and each call that a later result can belong to.
pub fn annotate_from(list: &mut MessageList, from: usize, tokenizer: Option<&dyn Tokenizer>) {
    if list.is_empty() {
        return;
    }
    ensure_ids(list);
    let from = from.min(list.len() - 1);
    let messages: Vec<_> = list
        .entries()
        .iter()
        .map(|entry| entry.message.as_ref())
        .collect();
    let links = Links::of(&messages);
    let start = safe_start(list.entries(), &messages, &links, from);
    let pieces = pieces(&messages, &links, start);
    let ids = group_ids(
        &messages,
        list.entries().get(..start).unwrap_or_default(),
        &pieces,
    );
    write_groups(list.entries_mut(), &pieces, &ids, start);
    if let Some(tokenizer) = tokenizer {
        count(list.entries_mut(), start, tokenizer);
    }
}

/// Moves the start back until no group and no pair is cut.
fn safe_start(entries: &[Entry], messages: &[&Message], links: &Links, from: usize) -> usize {
    // For each place the first message that any later message needs.
    let mut needed = links.reach.clone();
    let mut least = usize::MAX;
    for reach in needed.iter_mut().rev() {
        least = least.min(*reach);
        *reach = least;
    }
    // Reasoning before the start can belong to a call that came now.
    let is_thought = |place: usize| {
        let message = messages.get(place);
        message.is_some_and(|message| is_only_reasoning(message))
    };
    let earlier = |start: usize| {
        let needed = needed.get(start).copied().filter(|needed| *needed < start);
        needed.or_else(|| start.checked_sub(1).filter(|before| is_thought(*before)))
    };
    let mut start = start_of_group(entries, from.saturating_sub(1));
    while let Some(earlier) = earlier(start) {
        start = start_of_group(entries, earlier);
    }
    start
}

/// The first message of the messages side by side that have the same group.
fn start_of_group(entries: &[Entry], place: usize) -> usize {
    let id = |entry: &Entry| entry.marks.group.as_ref().map(|group| group.id.clone());
    let Some(group) = entries.get(place).and_then(id) else {
        return place;
    };
    let before = entries.get(..place).unwrap_or_default().iter().rev();
    let is_member = |entry: &&Entry| {
        entry
            .marks
            .group
            .as_ref()
            .is_some_and(|other| other.id == group)
    };
    place - before.take_while(is_member).count()
}

/// The id of the group of each span. Two groups never share one, also when two messages have the same id.
fn group_ids(messages: &[&Message], before: &[Entry], pieces: &[Piece]) -> Vec<String> {
    let groups = before.iter().filter_map(|entry| entry.marks.group.as_ref());
    let mut taken: TakenIds = groups.map(|group| group.id.clone()).collect();
    let mut ids: Vec<String> = Vec::with_capacity(pieces.len());
    for (place, piece) in pieces.iter().enumerate() {
        let id = if piece.root == place {
            taken.take(group_id(messages.get(piece.first).copied(), piece.first))
        } else {
            ids.get(piece.root).cloned().unwrap_or_default()
        };
        ids.push(id);
    }
    ids
}

fn write_groups(entries: &mut [Entry], pieces: &[Piece], ids: &[String], start: usize) {
    let before = entries.get(..start).unwrap_or_default().iter();
    let last_index = before
        .filter_map(|entry| Some(entry.marks.group.as_ref()?.index))
        .max();
    let mut next_index = last_index.map_or(0, |index| index.saturating_add(1));
    let mut indexes = HashMap::new();
    let mut visible = HashSet::new();
    for (piece, id) in pieces.iter().zip(ids) {
        let index = *indexes.entry(piece.root).or_insert_with(|| {
            let index = next_index;
            next_index = next_index.saturating_add(1);
            index
        });
        for entry in entries.get_mut(piece.first..piece.end).unwrap_or_default() {
            let group = entry
                .marks
                .group
                .get_or_insert_with(|| GroupMark::new("", piece.kind, index, piece.has_reasoning));
            group.id.clone_from(id);
            group.kind = piece.kind;
            group.index = index;
            group.has_reasoning = piece.has_reasoning;
            if !entry.is_excluded() {
                visible.insert(piece.root);
            }
        }
    }
    // A new result makes its hidden call visible again. A group is never cut in two.
    for piece in pieces.iter().filter(|piece| visible.contains(&piece.root)) {
        for entry in entries.get_mut(piece.first..piece.end).unwrap_or_default() {
            entry.marks.excluded = false;
        }
    }
}

fn count(entries: &mut [Entry], start: usize, tokenizer: &dyn Tokenizer) {
    for entry in entries.iter_mut().skip(start) {
        if let Some(group) = &mut entry.marks.group
            && group.token_count.is_none()
        {
            group.token_count = Some(tokenizer.count(&token_text(&entry.message)));
        }
    }
}

/// The tokens of all messages that the model sees, as far as they are counted.
#[must_use]
pub fn visible_tokens(list: &MessageList) -> u64 {
    let visible = list.entries().iter().filter(|entry| !entry.is_excluded());
    visible
        .filter_map(|entry| entry.marks.group.as_ref()?.token_count)
        .fold(0, u64::saturating_add)
}
