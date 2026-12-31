//! What the run learns from the list of one model call.
//!
//! A list can have messages that only this call has, for example from middleware. A summary of such a message must not go to the run.
//! So the run takes a summary only when it covers nothing but messages of the run.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::transcript::{Change, Entry, Marks, MessageKey};

/// Compares the list before and after a strategy. Gives the decisions, and the number of summaries that the run cannot take.
///
/// `recorded` has the ids of summaries that an earlier strategy of the same call gave to the run already.
pub(crate) fn decisions(
    before: &[Entry],
    after: &[Entry],
    recorded: &HashSet<&str>,
) -> (Vec<Change>, usize) {
    // A list without a run, for example of a program that calls a client itself. Nobody is there to learn a decision.
    if !after.iter().any(is_rooted) {
        return (Vec::new(), 0);
    }
    let mut view = View::new(before, after, recorded);
    view.accept();
    let mut changes = view.marks_of_messages(before);
    changes.extend(view.marks_of_replaced());
    changes.extend(view.summaries());
    let is_refused = |(index, one): &(usize, &Candidate<'_>)| {
        !view.outermost.contains_key(index) && !recorded.contains(one.id)
    };
    let refused = view.candidates.iter().enumerate().filter(is_refused);
    (changes, refused.count())
}

/// A new message of a strategy that says which messages it covers.
struct Candidate<'a> {
    place: usize,
    id: &'a str,
    covers: Vec<usize>,
    /// It covers a message that does not exist, or its id is not its own.
    is_broken: bool,
}

struct View<'a> {
    after: &'a [Entry],
    /// All messages with this id.
    places: HashMap<&'a str, Vec<usize>>,
    candidates: Vec<Candidate<'a>>,
    /// The candidate at a place of the list.
    by_place: HashMap<usize, usize>,
    /// The summaries that the run takes, in an order where an inner one comes before its outer one.
    accepted: Vec<usize>,
    /// For each accepted summary the one around all others.
    outermost: HashMap<usize, usize>,
    /// New messages without sources.
    loose: Vec<usize>,
    /// The strategy hid a message of this call only, and nobody knows whether its text is in a loose message.
    is_doubtful: bool,
}

impl<'a> View<'a> {
    fn new(before: &'a [Entry], after: &'a [Entry], recorded: &HashSet<&str>) -> Self {
        let mut places: HashMap<&str, Vec<usize>> = HashMap::new();
        for (place, entry) in after.iter().enumerate() {
            places.entry(id(entry)).or_default().push(place);
        }
        let old: HashMap<_, _> = before.iter().map(|entry| (id(entry), entry)).collect();
        // The id of a message of the run says nothing here: a strategy can give its summary an id that exists.
        let foreign = before.iter().filter(|entry| !is_rooted(entry));
        let foreign: HashSet<_> = foreign.map(id).collect();
        let is_new = |entry: &Entry| !foreign.contains(id(entry)) || recorded.contains(id(entry));
        let (mut candidates, mut loose) = (Vec::new(), Vec::new());
        for (place, entry) in after.iter().enumerate() {
            if is_rooted(entry) || !is_new(entry) {
                continue;
            }
            let group = entry.marks.group.as_ref();
            let covers = group.map_or(&[][..], |group| &group.summary_of_messages);
            if covers.is_empty() {
                loose.push(place);
                continue;
            }
            let found: Vec<_> = covers.iter().map(|id| places.get(id.as_str())).collect();
            let has_own_id = places.get(id(entry)).is_some_and(|all| all.len() == 1);
            candidates.push(Candidate {
                place,
                id: id(entry),
                is_broken: !has_own_id || found.iter().any(Option::is_none),
                covers: found.into_iter().flatten().flatten().copied().collect(),
            });
        }
        let hides_foreign = after.iter().any(|entry| {
            let was_hidden = old.get(id(entry)).is_none_or(|old| old.is_excluded());
            entry.is_excluded() && !was_hidden && !is_rooted(entry) && link(&entry.marks).is_none()
        });
        let is_doubtful = hides_foreign && !loose.is_empty();
        if is_doubtful {
            loose.clear();
        }
        let by_place = candidates
            .iter()
            .enumerate()
            .map(|(index, one)| (one.place, index))
            .collect();
        Self {
            after,
            places,
            candidates,
            by_place,
            accepted: Vec::new(),
            outermost: HashMap::new(),
            loose,
            is_doubtful,
        }
    }

    /// Finds the summaries that cover only messages of the run, also through other summaries.
    fn accept(&mut self) {
        let mut banned = HashSet::new();
        loop {
            self.accepted = self.rooted(&banned);
            self.outermost = self.outermost();
            let partial = self.partial();
            if partial.is_empty() {
                return;
            }
            banned.extend(partial);
        }
    }

    /// Accepts a summary when all that it covers is accepted. So two summaries that cover each other are never accepted.
    fn rooted(&self, banned: &HashSet<usize>) -> Vec<usize> {
        let mut waits: Vec<usize> = Vec::new();
        let mut outer: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut ready = Vec::new();
        for (index, candidate) in self.candidates.iter().enumerate() {
            let mut inner = 0;
            let mut is_possible = !candidate.is_broken && !banned.contains(&index);
            for place in &candidate.covers {
                if let Some(other) = self.by_place.get(place) {
                    outer.entry(*other).or_default().push(index);
                    inner += 1;
                } else if !self.after.get(*place).is_some_and(is_rooted) {
                    is_possible = false;
                }
            }
            waits.push(if is_possible { inner } else { usize::MAX });
            if is_possible && inner == 0 {
                ready.push(index);
            }
        }
        let mut accepted = Vec::new();
        while let Some(index) = ready.pop() {
            accepted.push(index);
            for other in outer.get(&index).into_iter().flatten() {
                if let Some(waits) = waits.get_mut(*other).filter(|waits| **waits != usize::MAX) {
                    *waits -= 1;
                    if *waits == 0 {
                        ready.push(*other);
                    }
                }
            }
        }
        accepted
    }

    fn outermost(&self) -> HashMap<usize, usize> {
        let mut outermost = HashMap::new();
        // The outer ones come last, so they are known first here.
        for index in self.accepted.iter().rev() {
            let own = outermost.get(index).copied().unwrap_or(*index);
            outermost.insert(*index, own);
            let covers = self
                .candidates
                .get(*index)
                .map_or(&[][..], |candidate| &candidate.covers);
            for inner in covers.iter().filter_map(|place| self.by_place.get(place)) {
                outermost.insert(*inner, own);
            }
        }
        outermost
    }

    /// The outermost summaries that cover only a part of what middleware made of one message.
    fn partial(&self) -> Vec<usize> {
        let mut parts: HashMap<MessageKey, Vec<usize>> = HashMap::new();
        for (place, entry) in self.after.iter().enumerate() {
            for key in entry.stands_for() {
                parts.entry(*key).or_default().push(place);
            }
        }
        parts.retain(|_, places| places.len() > 1);
        if parts.is_empty() {
            return Vec::new();
        }
        let mut covered_by = HashMap::new();
        for index in &self.accepted {
            let covers = self
                .candidates
                .get(*index)
                .map_or(&[][..], |candidate| &candidate.covers);
            covered_by.extend(
                covers
                    .iter()
                    .map(|place| (*place, self.outermost.get(index).copied())),
            );
        }
        let mut partial = Vec::new();
        for places in parts.values() {
            let summaries: HashSet<_> = places
                .iter()
                .map(|place| covered_by.get(place).copied().flatten())
                .collect();
            if summaries.len() > 1 {
                partial.extend(summaries.into_iter().flatten());
            }
        }
        partial
    }

    /// The new marks of messages that are in the run.
    fn marks_of_messages(&self, before: &[Entry]) -> Vec<Change> {
        let before: HashMap<_, _> = before
            .iter()
            .filter_map(|entry| Some((entry.key()?, &entry.marks)))
            .collect();
        let mut changes = Vec::new();
        for entry in self.after {
            let Some(key) = entry.key() else { continue };
            let old = before.get(&key).copied();
            let is_new = old.is_none_or(|old| !old.excluded);
            let mut marks = self.settled(&entry.marks, old);
            if self.is_doubtful && is_new && link(&marks).is_none() {
                undo(&mut marks, old);
            }
            if entry.is_changed() {
                forget_count(&mut marks);
            }
            if old != Some(&marks) {
                changes.push(Change::Marks { key, marks });
            }
        }
        changes
    }

    /// A summary of a message that middleware replaced covers the message of the run behind it.
    fn marks_of_replaced(&self) -> Vec<Change> {
        let mut changes = Vec::new();
        for entry in self
            .after
            .iter()
            .filter(|entry| !entry.stands_for().is_empty())
        {
            let marks = self.settled(&entry.marks, None);
            let summary = link(&marks).and_then(|id| self.candidate(id));
            if !marks.excluded || summary.is_none() {
                continue;
            }
            for key in entry.stands_for() {
                let mut marks = marks.clone();
                forget_count(&mut marks);
                changes.push(Change::Marks { key: *key, marks });
            }
        }
        changes
    }

    fn summaries(&self) -> Vec<Change> {
        // The first message of the run that each summary covers, also through other summaries.
        let mut firsts: HashMap<usize, usize> = HashMap::new();
        for index in &self.accepted {
            let covers = self
                .candidates
                .get(*index)
                .map_or(&[][..], |candidate| &candidate.covers);
            let first = covers.iter().map(|place| {
                let inner = self.by_place.get(place).and_then(|inner| firsts.get(inner));
                inner.copied().unwrap_or(*place)
            });
            if let Some(first) = first.min() {
                firsts.insert(*index, first);
            }
        }
        let mut found: Vec<_> = firsts
            .into_iter()
            .filter_map(|(index, first)| {
                Some((self.candidates.get(index)?.place, self.key_at(first)?))
            })
            .collect();
        for place in &self.loose {
            let after = (place + 1..self.after.len()).find_map(|next| self.key_at(next));
            let before = || (0..*place).rev().find_map(|earlier| self.key_at(earlier));
            found.extend(after.or_else(before).map(|key| (*place, key)));
        }
        found.sort_by_key(|(place, _)| *place);
        let summary = |(place, before): (usize, MessageKey)| {
            let entry = self.after.get(place)?;
            Some(Change::Summary {
                before,
                message: Arc::clone(&entry.message),
                marks: self.settled(&entry.marks, None),
            })
        };
        found.into_iter().filter_map(summary).collect()
    }

    /// The marks as the run can take them: a hidden message names a summary that the run has, or it is visible again.
    fn settled(&self, marks: &Marks, old: Option<&Marks>) -> Marks {
        let mut marks = marks.clone();
        let Some(id) = link(&marks).map(str::to_owned) else {
            return marks;
        };
        // When two messages have the id, nobody knows which one is the summary.
        let place = self.places.get(id.as_str());
        let place = place.filter(|places| places.len() == 1);
        let place = place.and_then(|places| places.first());
        let candidate = place.and_then(|place| self.by_place.get(place));
        let is_known = place
            .and_then(|place| self.after.get(*place))
            .is_some_and(is_rooted);
        let outermost = candidate.and_then(|index| self.outermost.get(index));
        if let Some(summary) = outermost.and_then(|index| self.candidates.get(*index)) {
            if let Some(group) = &mut marks.group {
                group.summarized_by = Some(summary.id.to_owned());
            }
        } else if !is_known && old.is_none_or(|old| link(old) != Some(&id)) {
            let is_whole = |old: &&Marks| link(old).is_none_or(|id| self.places.contains_key(id));
            undo(&mut marks, old.filter(is_whole));
        }
        marks
    }

    fn candidate(&self, id: &str) -> Option<usize> {
        let place = self.places.get(id)?.first()?;
        let index = self.by_place.get(place)?;
        self.outermost.contains_key(index).then_some(*index)
    }

    fn key_at(&self, place: usize) -> Option<MessageKey> {
        let entry = self.after.get(place)?;
        entry.key().or_else(|| entry.stands_for().first().copied())
    }
}

/// True for a message of the run, and for one that stands for a message of the run.
fn is_rooted(entry: &Entry) -> bool {
    entry.key().is_some() || !entry.stands_for().is_empty()
}

fn id(entry: &Entry) -> &str {
    entry.message.message_id.as_deref().unwrap_or_default()
}

fn link(marks: &Marks) -> Option<&str> {
    marks.group.as_ref()?.summarized_by.as_deref()
}

/// Gives a message the visibility that it had before.
pub(crate) fn undo(marks: &mut Marks, old: Option<&Marks>) {
    marks.excluded = old.is_some_and(|old| old.excluded);
    marks.exclude_reason = old.and_then(|old| old.exclude_reason.clone());
    if let Some(group) = &mut marks.group {
        group.summarized_by = old.and_then(link).map(str::to_owned);
    }
}

fn forget_count(marks: &mut Marks) {
    if let Some(group) = &mut marks.group {
        group.token_count = None;
    }
}
