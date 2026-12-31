//! The order of the messages before the first model call.

use std::collections::HashMap;

use agent_framework_core::transcript::Entry;
use agent_framework_core::types::{Content, ContentKind};

use crate::run::Run;

/// What a service sees in a message.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// It has a call.
    Call,
    /// It has only results.
    Result,
    /// It has only parts about approvals. A service does not get these, so the message separates nothing.
    Approval,
    /// It has only text and files.
    Plain,
    Other,
}

impl Run {
    /// Puts each result directly behind its call. Services refuse a message between the two, and a turn with a text next to an
    /// approval makes one. It only changes the order, and only for the model.
    pub(crate) fn arrange_input(&mut self) {
        self.drop_answered_requests();
        put_results_behind_calls(self.conversation.entries_mut());
    }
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
        Kind::Approval
    } else if contents.iter().all(is_plain) {
        Kind::Plain
    } else {
        Kind::Other
    }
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

/// For each message with results, the place of the last of its calls. The nearest open call with the same `call_id` counts, so an old
/// call that never got a result does not take a later one.
fn calls_of_results(entries: &[Entry], kinds: &[Kind]) -> Vec<Option<usize>> {
    let mut open: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut found = Vec::with_capacity(entries.len());
    for (place, (entry, kind)) in entries.iter().zip(kinds).enumerate() {
        let (mut last, mut is_paired) = (None, true);
        for content in &entry.message.contents {
            if let Some(call) = content.as_function_call() {
                open.entry(&call.call_id).or_default().push(place);
            } else if let Some(result) = content.as_function_result()
                && *kind == Kind::Result
            {
                match open.get_mut(result.call_id.as_str()).and_then(Vec::pop) {
                    Some(call) => last = last.max(Some(call)),
                    None => is_paired = false,
                }
            }
        }
        found.push(last.filter(|_| is_paired));
    }
    found
}
