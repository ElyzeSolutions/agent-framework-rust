//! Joins neighbor texts, and neighbor reasoning, into one part each.

use std::collections::HashMap;
use std::mem::take;

use serde_json::Value;

use crate::content::{Content, ContentKind, MergeMode};
use crate::get_property;

/// Joins texts with texts and reasoning with reasoning. A part of another type ends all joins and keeps its place.
pub(super) fn coalesce(contents: Vec<Content>) -> Vec<Content> {
    let mut done = Vec::with_capacity(contents.len());
    let mut texts = Runs::default();
    let mut reasoning = Runs::default();
    for content in contents {
        match &content.kind {
            ContentKind::Text(_) => {
                reasoning.finish(&mut done);
                texts.add_text(content);
            }
            ContentKind::Reasoning(body) => {
                texts.finish(&mut done);
                let facts = Facts {
                    id: body.id.clone().filter(|id| !id.is_empty()),
                    has_text: body.text.as_ref().is_some_and(|text| !text.is_empty()),
                    is_full: content.is_reasoning_text(),
                };
                reasoning.add_reasoning(content, facts);
            }
            _ => {
                texts.finish(&mut done);
                reasoning.finish(&mut done);
                done.push(content);
            }
        }
    }
    texts.finish(&mut done);
    reasoning.finish(&mut done);
    done
}

/// Joins all parts into the first one. The raw value of the first part does not stay, also when it is the only one.
pub(super) fn fold(run: Vec<Content>) -> Option<Content> {
    let mut parts = run.into_iter();
    let mut first = parts.next()?;
    first.raw.clear();
    parts.for_each(|later| first.join_same(later));
    Some(first)
}

/// Neighbor contents of one type, sorted into runs. Each run becomes one part.
#[derive(Default)]
struct Runs {
    runs: Vec<Vec<Content>>,
    /// The last run takes contents without a part id.
    open: Option<Facts>,
    /// The run of each part id. Parts of a stream can come in turns.
    parts: HashMap<String, usize>,
    /// The run of the last part with this reasoning id.
    last_parts: HashMap<String, usize>,
    /// The runs that have only updates of a whole reasoning item so far, by the id of the item. They wait for its first part. The
    /// items of a stream can come in turns.
    waiting: HashMap<String, Vec<usize>>,
}

/// What decides whether a reasoning joins.
#[derive(Default)]
struct Facts {
    id: Option<String>,
    has_text: bool,
    is_full: bool,
}

impl Runs {
    fn add_text(&mut self, content: Content) {
        if let Some(part) = part_id(&content) {
            self.add_part(part.to_owned(), content);
            return;
        }
        let first = self
            .open
            .is_some()
            .then(|| self.runs.last()?.first())
            .flatten();
        // An answer and a refusal never become one text.
        let joins = first.is_some_and(|first| first.output_kind() == content.output_kind());
        self.add_to_open(content, joins);
        self.open.get_or_insert_default();
    }

    fn add_reasoning(&mut self, content: Content, facts: Facts) {
        if let Some(part) = part_id(&content).map(str::to_owned) {
            // Updates of the whole item can come before its first part.
            let early = facts.id.as_ref().and_then(|id| self.waiting.remove(id));
            for early in early.into_iter().flatten() {
                self.start_part(&part, early);
            }
            let run = self.add_part(part, content);
            if let Some(id) = facts.id {
                self.last_parts.insert(id, run);
            }
            return;
        }
        if !facts.has_text && content.merge_mode != Some(MergeMode::Replace) {
            // An update of the whole item, for example its signature, belongs to its last part and is not a part of its own.
            let run = facts.id.as_ref().and_then(|id| self.last_parts.get(id));
            if let Some(run) = run.and_then(|run| self.runs.get_mut(*run)) {
                run.push(content);
                return;
            }
        }
        let joins = self.open.as_ref().is_some_and(|open| {
            let other_item = open.id.is_some() && facts.id.is_some() && open.id != facts.id;
            let other_kind = open.has_text && facts.has_text && open.is_full != facts.is_full;
            !other_item && !other_kind
        });
        self.add_to_open(content, joins);
        let open = self.open.get_or_insert_default();
        open.id = open.id.take().or(facts.id);
        open.has_text |= facts.has_text;
        open.is_full |= facts.is_full;
        if let Some(id) = &open.id {
            let last = self.runs.len().saturating_sub(1);
            let waiting = self.waiting.entry(id.clone()).or_default();
            if waiting.last() == Some(&last) {
                waiting.pop();
            }
            if !open.has_text {
                waiting.push(last);
            }
        }
    }

    /// Adds a content without a part id. When it does not join, the open run ends.
    fn add_to_open(&mut self, content: Content, joins: bool) {
        match self.runs.last_mut() {
            Some(run) if joins => run.push(content),
            _ => {
                self.open = None;
                self.runs.push(vec![content]);
            }
        }
    }

    /// Adds a content with a part id and ends the open run. Returns the position of its run.
    fn add_part(&mut self, part: String, content: Content) -> usize {
        self.open = None;
        let run = *self.parts.entry(part).or_insert(self.runs.len());
        match self.runs.get_mut(run) {
            Some(contents) => contents.push(content),
            None => self.runs.push(vec![content]),
        }
        run
    }

    /// The run `early` of a whole item becomes the start of this part, or goes to the end of the part when it is known already.
    fn start_part(&mut self, part: &str, early: usize) {
        let Some(known) = self.parts.get(part).copied() else {
            self.parts.insert(part.to_owned(), early);
            return;
        };
        if known != early {
            // An empty run gives no content at the end.
            let mut contents = self.runs.get_mut(early).map_or_default(take);
            if let Some(run) = self.runs.get_mut(known) {
                run.append(&mut contents);
            }
        }
    }

    fn finish(&mut self, done: &mut Vec<Content>) {
        // New maps: a map keeps its memory when it is cleared, and each later run would go through all of it again.
        done.extend(take(self).runs.into_iter().filter_map(fold));
    }
}

fn part_id(content: &Content) -> Option<&str> {
    let id = get_property(&content.additional_properties, "core", "stream_part_id");
    id.and_then(Value::as_str).filter(|id| !id.is_empty())
}
