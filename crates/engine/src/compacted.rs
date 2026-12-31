//! What compaction decided about the new messages of a run, in a form for a store.
//!
//! The answer of a run has each new message as it was. A history can also keep the decisions: a message that the model does not need
//! any more has its mark, and a summary stands in front of the messages that it replaces. Then the next run need not compact them
//! again.

use std::collections::{HashMap, HashSet};

use agent_framework_core::transcript::{Entry, Marks, MessageKey};
use agent_framework_core::types::Message;

use crate::LoopAnswer;

/// Where a message of the conversation is in the answer.
pub(crate) type MadePlaces = HashMap<MessageKey, usize>;

impl LoopAnswer {
    /// The new messages of the run with the decisions of compaction. `None`: there is no decision about them.
    ///
    /// Older messages are not here, and the store has them already. So a group of messages that began in an older run stays visible,
    /// and a summary counts only when it covers nothing but new messages. Otherwise the store would lose text, or one half of a call
    /// and its result.
    #[must_use]
    pub fn compacted_messages(&self) -> Option<Vec<Message>> {
        let is_touched = |entry: &Entry| entry.is_excluded() && self.place_of(entry).is_some();
        if !self.conversation.entries().iter().any(is_touched) {
            return None;
        }
        let view = View::new(self);
        let hidden = view.hidden();
        if hidden.is_empty() {
            return None;
        }
        Some(self.with_decisions(&view, &hidden))
    }

    fn place_of(&self, entry: &Entry) -> Option<usize> {
        self.made_places.get(&entry.key()?).copied()
    }

    fn with_decisions(
        &self,
        view: &View<'_>,
        hidden: &HashMap<usize, (&Entry, Option<&str>)>,
    ) -> Vec<Message> {
        // A service or compaction gave these ids for one run only. Two runs in one store must not have the same ones.
        let run = uuid::Uuid::new_v4().simple().to_string();
        let own_id = |place: usize| self.response.messages.get(place)?.message_id.clone();
        let mut ids: HashMap<&str, String> = HashMap::new();
        for (id, place) in &view.places {
            let kept = own_id(*place).unwrap_or_else(|| format!("{id}-{run}"));
            ids.insert(id, kept);
        }
        for id in view.summaries.keys() {
            ids.insert(id, format!("{id}-{run}"));
        }
        let new_id = |id: &str| ids.get(id).cloned().unwrap_or_else(|| id.to_owned());
        let write = |message: &mut Message, id: Option<&str>, marks: &Marks, by: Option<&str>| {
            let mut marks = marks.clone();
            if let Some(group) = &mut marks.group {
                group.summarized_by = by.map(new_id);
                let covers = group.summary_of_messages.iter();
                group.summary_of_messages = covers.map(|id| new_id(id)).collect();
            }
            marks.write(&mut message.additional_properties);
            if let Some(id) = id {
                message.message_id = Some(new_id(id));
            }
        };

        let mut before: HashMap<usize, Vec<&Summary<'_>>> = HashMap::new();
        for entry in self.conversation.entries() {
            let summary = id_of(entry).and_then(|id| view.summaries.get(id));
            if let Some(summary) = summary.filter(|summary| summary.is_entry(entry)) {
                before.entry(summary.first).or_default().push(summary);
            }
        }
        let count = self.response.messages.len() + view.summaries.len();
        let mut messages = Vec::with_capacity(count);
        for (place, message) in self.response.messages.iter().enumerate() {
            for summary in before.get(&place).into_iter().flatten() {
                let id = id_of(summary.entry);
                let mut marks = summary.entry.marks.clone();
                let by = id.and_then(|id| view.covered_by.get(id).copied());
                if by.is_none() {
                    show(&mut marks);
                }
                let mut message = Message::clone(&summary.entry.message);
                write(&mut message, id, &marks, by);
                messages.push(message);
            }
            let mut message = message.clone();
            if let Some((entry, by)) = hidden.get(&place) {
                write(&mut message, id_of(entry), &entry.marks, *by);
            }
            messages.push(message);
        }
        messages
    }
}

fn id_of(entry: &Entry) -> Option<&str> {
    let id = entry.message.message_id.as_deref();
    id.filter(|id| !id.is_empty())
}

fn show(marks: &mut Marks) {
    marks.excluded = false;
    marks.exclude_reason = None;
}

/// A summary that covers only new messages.
struct Summary<'a> {
    entry: &'a Entry,
    /// The place of the first message that it covers, also through another summary.
    first: usize,
}

impl Summary<'_> {
    fn is_entry(&self, entry: &Entry) -> bool {
        self.entry.key() == entry.key()
    }
}

struct View<'a> {
    answer: &'a LoopAnswer,
    /// The place in the answer for the id of a message.
    places: HashMap<&'a str, usize>,
    summaries: HashMap<&'a str, Summary<'a>>,
    /// The summary that stands for the message or for the summary with this id.
    covered_by: HashMap<&'a str, &'a str>,
}

impl<'a> View<'a> {
    fn new(answer: &'a LoopAnswer) -> Self {
        let entries = answer.conversation.entries();
        let mut places = HashMap::new();
        // An id that two messages have says nothing.
        let mut seen: HashSet<&str> = HashSet::new();
        let mut twice: HashSet<&str> = HashSet::new();
        for entry in entries {
            let Some(id) = id_of(entry) else { continue };
            if !seen.insert(id) {
                twice.insert(id);
            }
            if let Some(place) = answer.place_of(entry) {
                places.insert(id, place);
            }
        }
        places.retain(|id, _| !twice.contains(id));

        let is_summary = |entry: &&Entry| {
            // The conversation of the caller can have summaries of older runs.
            !covers(entry).is_empty()
                && entry.origin == agent_framework_core::transcript::Origin::Run
                && answer.place_of(entry).is_none()
        };
        let mut waiting: Vec<(&str, &Entry)> = entries
            .iter()
            .filter(is_summary)
            .filter_map(|entry| Some((id_of(entry)?, entry)))
            .filter(|(id, _)| !twice.contains(id))
            .collect();
        let mut summaries: HashMap<&str, Summary<'_>> = HashMap::new();
        // Each round takes the summaries whose sources are all known. So two that cover each other are never taken.
        loop {
            let count = waiting.len();
            waiting.retain(|(id, entry)| {
                let first = |id: &String| {
                    let place = places.get(id.as_str()).copied();
                    place.or_else(|| Some(summaries.get(id.as_str())?.first))
                };
                let firsts: Option<Vec<usize>> = covers(entry).iter().map(first).collect();
                let Some(first) = firsts.and_then(|all| all.into_iter().min()) else {
                    return true;
                };
                summaries.insert(id, Summary { entry, first });
                false
            });
            if waiting.len() == count {
                break;
            }
        }
        let mut covered_by = HashMap::new();
        for (id, summary) in &summaries {
            let sources = covers(summary.entry).iter();
            covered_by.extend(sources.map(|source| (source.as_str(), *id)));
        }
        Self {
            answer,
            places,
            summaries,
            covered_by,
        }
    }

    /// The places of the messages that a store can hide, and the summary for each one.
    fn hidden(&self) -> HashMap<usize, (&'a Entry, Option<&'a str>)> {
        let entries = self.answer.conversation.entries();
        // A group must stay together: a call without its result makes a conversation that no service takes.
        let mut whole: HashMap<&str, bool> = HashMap::new();
        for entry in entries {
            if let Some(group) = &entry.marks.group {
                let can_go = self.can_go(entry);
                let is_whole = whole.entry(group.id.as_str()).or_insert(true);
                *is_whole &= can_go;
            }
        }
        let mut hidden = HashMap::new();
        for entry in entries.iter().filter(|entry| self.can_go(entry)) {
            let group = entry.marks.group.as_ref();
            let is_whole = group.is_none_or(|group| whole.get(group.id.as_str()) == Some(&true));
            if let Some(place) = self.answer.place_of(entry).filter(|_| is_whole) {
                let by = id_of(entry).and_then(|id| self.covered_by.get(id).copied());
                hidden.insert(place, (entry, by));
            }
        }
        hidden
    }

    /// The message is new and hidden, and its summary, if it has one, is there.
    fn can_go(&self, entry: &Entry) -> bool {
        let group = entry.marks.group.as_ref();
        let has_link = group.is_some_and(|group| group.summarized_by.is_some());
        let is_covered = id_of(entry).is_some_and(|id| self.covered_by.contains_key(id));
        entry.is_excluded() && self.answer.place_of(entry).is_some() && (!has_link || is_covered)
    }
}

fn covers(entry: &Entry) -> &[String] {
    let group = entry.marks.group.as_ref();
    group.map_or(&[], |group| &group.summary_of_messages)
}
