//! The order of the messages before a model call that starts with a history.

mod hidden;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::transcript::{Entry, Transcript};
use agent_framework_core::types::{Content, ContentKind, Message, Role};

use crate::approvals::clean;
use crate::run::Run;

/// What a service sees in a message.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// It has a call.
    Call,
    /// It has only results.
    Result,
    /// It has only parts about approvals, or compaction hid its other parts. A service does not get it, so it separates nothing.
    Unseen,
    /// It has only text and files.
    Plain,
    Other,
}

impl Run {
    /// Before the first model call.
    pub(crate) fn arrange_input(&mut self) {
        arrange(&mut self.conversation);
    }
}

/// Makes a conversation that a service accepts. Requests that have an answer are nothing for the model, and open ones would be calls
/// without a result. Each result goes directly behind its call: services refuse a message between the two, and a turn with a text next
/// to an approval makes one. It changes only what the model sees.
pub(crate) fn arrange(conversation: &mut Transcript) {
    clean(conversation);
    hidden::show_other_halves(conversation.entries_mut());
    split_host_results(conversation.entries_mut());
    put_results_behind_calls(conversation.entries_mut());
}

fn kind_of(entry: &Entry) -> Kind {
    let contents = &entry.message.contents;
    let is_approval = |content: &Content| {
        matches!(
            content.kind,
            ContentKind::ApprovalRequest(_) | ContentKind::ApprovalResponse(_)
        )
    };
    let is_plain = |content: &Content| {
        content.as_text_content().is_some() || content.as_media().is_some() || is_approval(content)
    };
    let is_result = |content: &Content| content.as_function_result().is_some();
    if contents
        .iter()
        .any(|content| content.as_function_call().is_some())
    {
        Kind::Call
    } else if !contents.is_empty() && contents.iter().all(is_result) {
        Kind::Result
    } else if contents.iter().all(is_approval) {
        Kind::Unseen
    } else if contents.iter().all(is_plain) {
        // A hidden question also shows where a new turn starts.
        Kind::Plain
    } else if entry.is_excluded() {
        Kind::Unseen
    } else {
        Kind::Other
    }
}

/// A caller can send the result of its own call and a text in one message, and a history keeps this message. The result gets a
/// message of its own in front of the text, so that it can go behind its call.
fn split_host_results(entries: &mut Vec<Entry>) {
    let is_result = |content: &Content| content.as_function_result().is_some();
    let is_mixed = |entry: &Entry| {
        let contents = &entry.message.contents;
        entry.message.role == Role::USER
            && contents.iter().any(is_result)
            && !contents.iter().all(is_result)
    };
    if !entries.iter().any(is_mixed) {
        return;
    }
    let mut host_calls: HashSet<String> = HashSet::new();
    let mut split = Vec::with_capacity(entries.len() + 1);
    for mut entry in std::mem::take(entries) {
        let contents = entry.message.contents.iter();
        let calls = contents.filter(|content| content.user_input_request);
        let calls = calls.filter_map(Content::as_function_call);
        host_calls.extend(calls.map(|call| call.call_id.clone()));
        if is_mixed(&entry) {
            let mut rest = Message::clone(&entry.message);
            let (results, others): (Vec<_>, Vec<_>) =
                rest.contents.into_iter().partition(|content| {
                    let result = content.as_function_result();
                    result.is_some_and(|result| host_calls.contains(&result.call_id))
                });
            if !results.is_empty() {
                let mut own = Entry::new(Message::tool(results), entry.origin.clone());
                own.marks.clone_from(&entry.marks);
                split.push(own);
                rest.contents = others;
                entry.message = Arc::new(rest);
            }
        }
        if !entry.message.contents.is_empty() {
            split.push(entry);
        }
    }
    *entries = split;
}

/// Moves a message with results up, directly behind the last of its calls. It stays when one of its results has no open call, when
/// something other than plain text is between, or when nothing plain is between.
fn put_results_behind_calls(entries: &mut Vec<Entry>) {
    let kinds: Vec<Kind> = entries.iter().map(kind_of).collect();
    // For each place, the first plain message after a call and the number of other messages, so that a look is one step.
    let mut next_plain = vec![None; kinds.len() + 1];
    let mut others = vec![0_usize; kinds.len() + 1];
    for (place, kind) in kinds.iter().enumerate().rev() {
        let later = next_plain.get(place + 1).copied().flatten();
        if let Some(slot) = next_plain.get_mut(place) {
            *slot = if *kind == Kind::Plain {
                Some(place)
            } else {
                later
            };
        }
    }
    for (place, kind) in kinds.iter().enumerate() {
        let before = others.get(place).copied().unwrap_or_default();
        if let Some(slot) = others.get_mut(place + 1) {
            *slot = before + usize::from(*kind == Kind::Other);
        }
    }
    let count_others = |place: usize| others.get(place).copied().unwrap_or_default();
    let mut moves: Vec<Option<usize>> = Vec::with_capacity(kinds.len());
    for (place, call) in calls_of_results(entries, &kinds).into_iter().enumerate() {
        moves.push(call.and_then(|call| {
            let has_others = count_others(place) > count_others(call + 1);
            let gap = next_plain.get(call + 1).copied().flatten();
            gap.filter(|gap| *gap < place && !has_others)
        }));
    }
    if moves.iter().all(Option::is_none) {
        return;
    }
    // A moved message sorts before the message at its new place. The sort keeps the order of equal places.
    let mut places = moves.iter().enumerate().map(|(place, gap)| match gap {
        Some(gap) => (*gap, 0),
        None => (place, 1),
    });
    let mut sorted: Vec<_> = std::mem::take(entries)
        .into_iter()
        .map(|entry| (places.next().unwrap_or((usize::MAX, 1)), entry))
        .collect();
    sorted.sort_by_key(|(place, _)| *place);
    entries.extend(sorted.into_iter().map(|(_, entry)| entry));
}

/// For each message with results, the place of the last of its calls. The framework id names a call. Without it, the nearest open call
/// with the same `call_id` counts, so an old call that never got a result does not take a later one.
fn calls_of_results(entries: &[Entry], kinds: &[Kind]) -> Vec<Option<usize>> {
    let mut open = OpenCalls::default();
    let mut found = Vec::with_capacity(entries.len());
    for (place, (entry, kind)) in entries.iter().zip(kinds).enumerate() {
        let (mut last, mut is_paired) = (None, true);
        for content in &entry.message.contents {
            if let Some(call) = content.as_function_call() {
                open.add(&call.call_id, call.id.as_deref(), place);
            } else if let Some(result) = content.as_function_result()
                && *kind == Kind::Result
            {
                match open.take(&result.call_id, result.id.as_deref()) {
                    Some(call) => last = last.max(Some(call)),
                    None => is_paired = false,
                }
            }
        }
        found.push(last.filter(|_| is_paired));
    }
    found
}

/// The calls that have no result yet.
#[derive(Default)]
struct OpenCalls<'a> {
    /// The framework id and the place of each call, for each `call_id`.
    by_call: HashMap<&'a str, Vec<(Option<&'a str>, usize)>>,
    /// The place of a call with this `call_id` and this framework id. A call that `by_call` has and this does not is closed.
    by_id: HashMap<(&'a str, &'a str), usize>,
}

impl<'a> OpenCalls<'a> {
    fn add(&mut self, call_id: &'a str, id: Option<&'a str>, place: usize) {
        self.by_call.entry(call_id).or_default().push((id, place));
        if let Some(id) = id {
            self.by_id.insert((call_id, id), place);
        }
    }

    fn take(&mut self, call_id: &'a str, id: Option<&'a str>) -> Option<usize> {
        if let Some(place) = id.and_then(|id| self.by_id.remove(&(call_id, id))) {
            return Some(place);
        }
        let open = self.by_call.get_mut(call_id)?;
        while let Some((id, place)) = open.pop() {
            let is_open = id.is_none_or(|id| self.by_id.remove(&(call_id, id)).is_some());
            if is_open {
                return Some(place);
            }
        }
        None
    }
}
