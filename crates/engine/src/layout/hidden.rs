//! Messages that compaction hid.
//!
//! A person can approve a call after compaction hid it in the history. Its result comes then, and the model must see both.

use std::collections::HashMap;

use agent_framework_core::transcript::Entry;

use super::OpenCalls;

/// Shows a hidden message again when the model sees its other half: the call of a result, or the result of a call. The messages of the
/// same group beside it come too, for example the reasoning before a call.
pub(super) fn show_other_halves(entries: &mut [Entry]) {
    if !entries.iter().any(Entry::is_excluded) {
        return;
    }
    let links = links(entries);
    let visible = links.keys().copied();
    let mut waiting: Vec<usize> = visible
        .filter(|place| entries.get(*place).is_some_and(|one| !one.is_excluded()))
        .collect();
    while let Some(place) = waiting.pop() {
        for other in links.get(&place).into_iter().flatten() {
            show(entries, *other, &mut waiting);
        }
    }
}

/// The messages with a call and with its result, in both directions.
fn links(entries: &[Entry]) -> HashMap<usize, Vec<usize>> {
    let mut open = OpenCalls::default();
    let mut links: HashMap<usize, Vec<usize>> = HashMap::new();
    for (place, entry) in entries.iter().enumerate() {
        for content in &entry.message.contents {
            if let Some(call) = content.as_function_call() {
                open.add(&call.call_id, call.id.as_deref(), place);
            } else if let Some(result) = content.as_function_result()
                && let Some(call) = open.take(&result.call_id, result.id.as_deref())
            {
                links.entry(call).or_default().push(place);
                links.entry(place).or_default().push(call);
            }
        }
    }
    links
}

/// Shows one message and its group around it.
fn show(entries: &mut [Entry], place: usize, shown: &mut Vec<usize>) {
    let group = |entry: &Entry| Some(entry.marks.group.as_ref()?.id.clone());
    let Some(own) = entries.get(place).filter(|entry| entry.is_excluded()) else {
        return;
    };
    let id = group(own);
    let is_member = |entry: &Entry| entry.is_excluded() && id.is_some() && group(entry) == id;
    let (before, behind) = entries.split_at(place);
    let before = before.iter().rev().take_while(|one| is_member(one)).count();
    let behind = behind.iter().skip(1).take_while(|one| is_member(one));
    let places = place - before..place + 1 + behind.count();
    shown.extend(places.clone());
    for entry in entries.get_mut(places).unwrap_or_default() {
        entry.marks.excluded = false;
        entry.marks.exclude_reason = None;
    }
}
