//! Small strategies in the place of the ones of the compaction crate. The loop does not know that crate.

use std::ops::Range;
use std::sync::Arc;

use agent_framework_core::transcript::{Change, Entry, Marks, MessageKey, MessageList, Origin};
use agent_framework_core::types::{Message, Result, Role};
use agent_framework_core::{BoxFuture, CompactionStrategy};
use agent_framework_testkit::results;

/// The message of the run behind an entry.
fn key(entry: &Entry) -> Option<MessageKey> {
    entry.key().or_else(|| entry.stands_for().first().copied())
}

/// Hides the message at `index` and tells the run.
pub fn hide(messages: &mut MessageList, index: usize) {
    let entry = &mut messages.entries_mut()[index];
    entry.marks.exclude("test_compaction");
    let (key, marks) = (key(entry), entry.marks.clone());
    if let Some(key) = key {
        messages.record(Change::Marks { key, marks });
    }
}

/// Hides these messages and puts a summary before them.
pub fn summarize(messages: &mut MessageList, range: Range<usize>, summary: Message) {
    let summary = Arc::new(summary);
    let before = key(&messages.entries()[range.start]);
    range.clone().for_each(|index| hide(messages, index));
    let entry = Entry::new(Arc::clone(&summary), Origin::ThisCall);
    messages.entries_mut().insert(range.start, entry);
    if let Some(before) = before {
        messages.record(Change::Summary {
            before,
            message: summary,
            marks: Marks::default(),
        });
    }
}

/// Keeps only so many of the last messages.
pub struct KeepLast(pub usize);

impl CompactionStrategy for KeepLast {
    fn name(&self) -> &'static str {
        "keep last"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let end = messages.len().saturating_sub(self.0);
        for index in 0..end {
            if !messages.entries()[index].is_excluded() {
                hide(messages, index);
            }
        }
        Box::pin(std::future::ready(Ok(end > 0)))
    }
}

/// The same, and it makes sense only for a history that the program keeps.
pub struct ForLocalHistory;

impl CompactionStrategy for ForLocalHistory {
    fn name(&self) -> &'static str {
        "for local history"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        KeepLast(1).compact(messages)
    }

    fn requires_client_managed_history(&self) -> bool {
        true
    }
}

/// Puts one summary in the place of each finished call, but not of the last one.
pub struct SummarizeResults;

const START: &str = "[Tool results:";

/// True for a summary of [`SummarizeResults`].
pub fn is_summary(text: &str) -> bool {
    text.starts_with(START)
}

/// The visible groups of calls with their results.
fn groups(messages: &MessageList) -> Vec<Range<usize>> {
    let mut groups: Vec<Range<usize>> = Vec::new();
    for (index, entry) in messages.entries().iter().enumerate() {
        if entry.is_excluded() {
            continue;
        }
        let message = &entry.message;
        let mut contents = message.contents.iter();
        if contents.any(|content| content.as_function_call().is_some()) {
            groups.push(index..index + 1);
        } else if message.role == Role::TOOL
            && let Some(group) = groups.last_mut()
        {
            group.end = index + 1;
        }
    }
    groups
}

impl CompactionStrategy for SummarizeResults {
    fn name(&self) -> &'static str {
        "summarize results"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let mut groups = groups(messages);
        groups.pop();
        let has_changed = !groups.is_empty();
        // From the end, so the places before stay the same.
        for group in groups.into_iter().rev() {
            let old = &messages.entries()[group.clone()];
            let texts = results(old.iter().map(|entry| entry.message.as_ref()));
            let texts: Vec<&str> = texts.into_iter().map(|(_, text)| text).collect();
            let summary = Message::assistant(format!("{START} {}]", texts.join("; ")));
            summarize(messages, group, summary);
        }
        Box::pin(std::future::ready(Ok(has_changed)))
    }
}
