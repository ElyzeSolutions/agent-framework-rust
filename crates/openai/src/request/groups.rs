//! Checks that each call which follows from reasoning goes back with its reasoning.
//!
//! The service refuses such a call without its reasoning. The error comes here, before a request, and it names each item.

use std::collections::{HashMap, HashSet};

use agent_framework_core::transcript::Entry;
use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind, Result, Role};

use super::reasoning::Reasoning;
use super::search::{Key, Side};

#[derive(Default)]
struct Group<'a> {
    has_reasoning: bool,
    reasoning: Vec<Option<&'a str>>,
    calls: Vec<&'a str>,
}

/// Searches that go back as an item.
pub(super) fn replayable_searches<'a>(entries: &[&'a Entry]) -> HashSet<Key<'a>> {
    let contents = entries.iter().flat_map(|entry| &entry.message.contents);
    contents
        .filter_map(Side::of)
        .filter(Side::is_replayable)
        .map(|side| side.key())
        .collect()
}

/// Checks all groups of messages.
pub(super) fn check(
    entries: &[&Entry],
    reasoning: &Reasoning<'_>,
    searches: &HashSet<Key<'_>>,
) -> Result<()> {
    let groups = collect(entries, searches);
    let mut places: HashMap<&str, usize> = HashMap::new();
    let mut in_two_groups = HashSet::new();
    for (place, (_, group)) in groups.iter().enumerate() {
        for id in group.reasoning.iter().flatten() {
            if *places.entry(id).or_insert(place) != place {
                in_two_groups.insert(*id);
            }
        }
    }
    let is_missing = |id: &str| !reasoning.has(id) || in_two_groups.contains(id);
    let mut broken = Vec::new();
    for (name, group) in &groups {
        if !group.has_reasoning || group.calls.is_empty() {
            continue;
        }
        let mut missing: Vec<String> = Vec::new();
        for id in first_of_each(&group.reasoning) {
            match id {
                None => missing.push("<missing provider reasoning id>".to_owned()),
                Some(id) if is_missing(id) => missing.push(id.to_owned()),
                Some(_) => {}
            }
        }
        if group.reasoning.is_empty() {
            missing.push(format!("<reasoning item from compacted group {name}>"));
        }
        if !missing.is_empty() {
            let calls = first_of_each(&group.calls).join(", ");
            let ids = missing.join(", ");
            broken.push(format!("reasoning item(s) {ids} for call(s) {calls}"));
        }
    }
    if broken.is_empty() {
        return Ok(());
    }
    let text = format!(
        "Stateless replay cannot reconstruct {} because required reasoning replay data is missing or invalid. Keep the encrypted \
         reasoning content of each reasoning item in the saved history, use service-side continuation, or use explicitly configured \
         atomic compaction to exclude each complete reasoning/tool-call group.",
        broken.join("; ")
    );
    Err(Error::new(ErrorKind::ChatClientInvalidRequest, text))
}

fn first_of_each<T: Copy + Eq + std::hash::Hash>(values: &[T]) -> Vec<T> {
    let mut seen = HashSet::new();
    values.iter().copied().filter(|v| seen.insert(*v)).collect()
}

/// The groups in the order in which they start.
fn collect<'a>(entries: &[&'a Entry], searches: &HashSet<Key<'_>>) -> Vec<(String, Group<'a>)> {
    let mut groups: Vec<(String, Group<'a>)> = Vec::new();
    let mut places: HashMap<String, usize> = HashMap::new();
    let (mut open_reasoning, mut open_tools): (Option<String>, Option<String>) = (None, None);
    for (index, entry) in entries.iter().enumerate() {
        let message = &entry.message;
        let reasoning: Vec<_> = message
            .contents
            .iter()
            .filter_map(Content::as_reasoning)
            .map(|body| body.id.as_deref().filter(|id| !id.is_empty()))
            .collect();
        let calls: Vec<_> = message
            .contents
            .iter()
            .filter_map(|content| call_id(content, searches))
            .collect();
        let own = || format!("message_{index}");
        let mark = entry.marks.group.as_ref();
        let name = if let Some(mark) = mark {
            mark.id.clone()
        } else if message.role == Role::ASSISTANT && !calls.is_empty() {
            let name = open_reasoning.take().unwrap_or_else(own);
            open_tools = Some(name.clone());
            name
        } else if message.role == Role::ASSISTANT && !reasoning.is_empty() {
            open_reasoning.get_or_insert_with(own).clone()
        } else if let Some(name) = open_tools.clone().filter(|_| message.role == Role::TOOL) {
            name
        } else {
            (open_reasoning, open_tools) = (None, None);
            own()
        };
        let place = *places.entry(name).or_insert_with_key(|name| {
            groups.push((name.clone(), Group::default()));
            groups.len() - 1
        });
        if let Some((_, group)) = groups.get_mut(place) {
            group.has_reasoning |= !reasoning.is_empty() || mark.is_some_and(|m| m.has_reasoning);
            group.reasoning.extend(reasoning);
            group.calls.extend(calls);
        }
    }
    groups
}

/// The id of a call or of a result that needs its reasoning. Shell items do not need it.
fn call_id<'a>(content: &'a Content, searches: &HashSet<Key<'_>>) -> Option<&'a str> {
    let id = match &content.kind {
        ContentKind::FunctionCall(call) => &call.call_id,
        ContentKind::FunctionResult(result) => &result.call_id,
        ContentKind::ComputerCall(call) => &call.call_id,
        ContentKind::ComputerResult(result) => &result.call_id,
        ContentKind::McpCall(call) => &call.call_id,
        ContentKind::McpResult(result) => &result.call_id,
        ContentKind::SearchCall(_) | ContentKind::SearchResult(_) => {
            let key = Side::of(content)?.key();
            return searches.contains(&key).then_some(key.1);
        }
        _ => return None,
    };
    Some(id.as_str()).filter(|id| !id.is_empty())
}
