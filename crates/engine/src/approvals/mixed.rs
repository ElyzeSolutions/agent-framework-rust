//! Puts the answers of an input into a batch that waits for the host.
//!
//! Answers with a framework id come first, because they name their call. A result without one can only take the one place that is
//! left. An answer that contradicts another one stops the run before anything changes.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind, JsonMap, Result};

use super::bind::{Bound, bind};
use super::correlate::Place;
use super::state::{CallRef, Item, ItemKind, Pause, request_id};

/// A part of the input that can be an answer.
#[derive(Clone, Copy)]
pub(crate) struct Answer<'a> {
    pub(crate) place: Place,
    pub(crate) content: &'a Content,
    /// For a result without a framework id: it stands behind the call that waits, or nobody knows its call.
    pub(crate) can_be_new: bool,
}

/// A result, without its content.
struct Ids<'a> {
    call_id: &'a str,
    id: Option<&'a str>,
}

/// Puts each answer into its item. The places are the ones of the answers that belong to this batch.
pub(crate) fn stage(
    pause: &mut Pause,
    pending: &[Content],
    answers: &[Answer<'_>],
) -> Result<HashSet<Place>> {
    let mut used = HashSet::new();
    let was_staged: Vec<bool> = pause
        .items
        .iter()
        .map(|item| item.response.is_some())
        .collect();
    for answer in answers {
        let Some(ids) = result_ids(answer.content) else {
            if stage_decision(pause, pending, answer.content)? {
                used.insert(answer.place);
            }
            continue;
        };
        if ids.id.is_none() {
            continue;
        }
        let mut items = pause.items.iter_mut();
        let item = items.find(|item| {
            item.request.as_ref().and_then(host_ids).is_some_and(|own| {
                item.kind == ItemKind::Host
                    && own.id.as_deref() == ids.id
                    && own.call_id.as_deref() == Some(ids.call_id)
            })
        });
        let Some(item) = item else {
            continue;
        };
        match &item.response {
            Some(known) if !is_same(known, answer.content) => {
                let name = ids.id.unwrap_or_default();
                return Err(conflict(name));
            }
            Some(_) => {}
            None => item.response = Some(answer.content.detached()),
        }
        used.insert(answer.place);
    }
    stage_results_without_id(pause, answers, &was_staged, &mut used)?;
    Ok(used)
}

/// True when the answer decides an item.
fn stage_decision(pause: &mut Pause, pending: &[Content], answer: &Content) -> Result<bool> {
    let Some(bound) = bind(pending, answer) else {
        return Ok(false);
    };
    let mut items = pause.items.iter_mut();
    let item = items.find(|item| {
        let request = item.request.as_ref();
        item.kind == ItemKind::Approval
            && request.is_some_and(|request| request_id(request) == bound.request_id)
    });
    let Some(item) = item else {
        return Ok(false);
    };
    match item.response.as_ref().and_then(Bound::from_saved) {
        Some(known) if known.is_yes() != bound.is_yes() => Err(conflict(&bound.request_id)),
        Some(_) => Ok(true),
        None => {
            item.response = Some(bound.response);
            Ok(true)
        }
    }
}

fn stage_results_without_id(
    pause: &mut Pause,
    answers: &[Answer<'_>],
    was_staged: &[bool],
    used: &mut HashSet<Place>,
) -> Result<()> {
    let mut by_call: HashMap<&str, Vec<&Answer<'_>>> = HashMap::new();
    let mut order = Vec::new();
    for answer in answers.iter().filter(|answer| answer.can_be_new) {
        if let Some(ids) = result_ids(answer.content).filter(|ids| ids.id.is_none()) {
            let same = by_call.entry(ids.call_id).or_default();
            if same.is_empty() {
                order.push(ids.call_id);
            }
            same.push(answer);
        }
    }
    for call_id in order {
        let results = by_call.remove(call_id).unwrap_or_default();
        let Some(first) = results.first() else {
            continue;
        };
        let is_of_call = |item: &Item| {
            let ids = item.request.as_ref().and_then(host_ids);
            item.kind == ItemKind::Host
                && ids.is_some_and(|ids| ids.call_id.as_deref() == Some(call_id))
        };
        let same_call = || (0..).zip(&pause.items).filter(|(_, item)| is_of_call(item));
        let open: Vec<usize> = same_call()
            .filter(|(_, item)| item.response.is_none())
            .map(|(place, _)| place)
            .collect();
        if same_call().next().is_none() || open.len() > 1 {
            continue;
        }
        // A copy of an answer from an earlier run could be meant for that call, and not for the open one.
        let is_copy = same_call().any(|(place, item)| {
            let is_old = was_staged.get(place).copied().unwrap_or_default();
            let known = item.response.as_ref();
            is_old && known.is_some_and(|known| is_same(known, first.content))
        });
        if results
            .iter()
            .any(|result| !is_same(result.content, first.content))
        {
            return Err(several("Conflicting id-less Host responses", call_id));
        }
        match open.first() {
            Some(_) if is_copy => {
                return Err(several("Ambiguous id-less Host response", call_id));
            }
            Some(place) => {
                if let Some(item) = pause.items.get_mut(*place) {
                    item.response = Some(first.content.detached());
                }
            }
            None => {
                // A result with an id is stronger than one without. Two different ones without an id contradict each other.
                let mut known = same_call().filter_map(|(_, item)| item.response.as_ref());
                let is_known = known.any(|known| {
                    is_same(known, first.content)
                        || result_ids(known).is_some_and(|ids| ids.id.is_some())
                });
                if !is_known {
                    return Err(several("Conflicting id-less Host responses", call_id));
                }
            }
        }
        used.extend(results.iter().map(|result| result.place));
    }
    Ok(())
}

/// The ids of a call for the host, or of the call that asked a question.
fn host_ids(call: &Content) -> Option<CallRef> {
    let mut ids = CallRef::of(call);
    ids.id = ids.id.filter(|id| !id.is_empty());
    ids.call_id.is_some().then_some(ids)
}

/// The ids of a result of the host.
fn result_ids(result: &Content) -> Option<Ids<'_>> {
    let (call_id, id) = match &result.kind {
        ContentKind::FunctionResult(result) => (&result.call_id, result.id.as_deref()),
        ContentKind::ComputerResult(result) => (&result.call_id, result.id.as_deref()),
        _ => return None,
    };
    let id = id.filter(|id| !id.is_empty());
    Some(Ids { call_id, id })
}

/// Compares two answers. Only the framework id can be different, because a program can leave it out.
pub(crate) fn is_same(one: &Content, other: &Content) -> bool {
    let without_id = |content: &Content| -> JsonMap {
        let mut json = content.to_json();
        json.remove("id");
        json
    };
    without_id(one) == without_id(other)
}

/// The same answer to the same call. Two framework ids are two calls, also when all the rest is equal.
pub(crate) fn is_copy(one: &Content, other: &Content) -> bool {
    let id = |content: &Content| CallRef::of(content).id.filter(|id| !id.is_empty());
    let is_other_call = matches!((id(one), id(other)), (Some(one), Some(other)) if one != other);
    !is_other_call && is_same(one, other)
}

/// Two answers to one call say different things.
pub(crate) fn conflict(id: &str) -> Error {
    let text = format!("Conflicting response for mixed pause occurrence '{id}'.");
    Error::new(ErrorKind::AgentInvalidRequest, text)
}

fn several(problem: &str, call_id: &str) -> Error {
    let text = format!("{problem} for mixed pause call_id '{call_id}'.");
    Error::new(ErrorKind::AgentInvalidRequest, text)
}
