//! Decides what the answers of an input allow. It reads and changes only the record of the session, in one step.
//!
//! A call that it releases is gone from the record. So the same answer never runs a call twice, also when two runs have it.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result};

use super::bind::{Bound, bind};
use super::correlate::Place;
use super::mixed::{Answer, stage};
use super::state::{Approvals, CallRef, Group, Item, ItemKind, Pause, call_in, request_id};
use crate::contents::{give_id, is_hosted_approval};

/// What the run may do.
#[derive(Debug, Default)]
pub(crate) struct Decision {
    /// Something of a batch is missing. The caller gets these requests again, and nothing runs. With a batch that waits for the
    /// host, there are none.
    pub(crate) waiting: Option<Vec<Content>>,
    /// The work, in the order of the input.
    pub(crate) units: Vec<Unit>,
    /// The answers for tools of the service, made again from the record.
    pub(crate) hosted: HashMap<Place, Content>,
    /// The parts of the input that are results for the batch.
    pub(crate) used: HashSet<Place>,
    /// Answers that mean no request of this session.
    pub(crate) refused: Vec<Refused>,
    /// Input that waited with the batch.
    pub(crate) saved_input: Vec<Message>,
    /// Requests that wait for a decision of their own.
    pub(crate) rest: Vec<Content>,
}

/// An answer that allows nothing.
#[derive(Debug)]
pub(crate) struct Refused {
    pub(crate) place: Place,
    pub(crate) id: String,
    /// A request for this call still waits.
    pub(crate) has_request: bool,
}

/// Calls that belong together. Their results go to one place.
#[derive(Debug)]
pub(crate) struct Unit {
    /// The last answer that this work needed.
    pub(crate) place: Place,
    pub(crate) parts: Vec<Part>,
}

/// One call of a [`Unit`].
#[derive(Debug, Clone)]
pub(crate) enum Part {
    /// A person said yes to exactly this call. The text is the id of the request.
    Approved(Content, String),
    /// A person said no.
    Rejected(Content, String),
    /// The call needed no approval and waited for the others.
    Hidden(Content),
    /// The call waited for the host.
    Deferred(Content),
    /// The result of the host for this call, or a result from before the pause. The caller knows it.
    Known {
        call: CallRef,
        /// The call that the host got.
        request: Option<Box<Content>>,
        result: Content,
    },
}

impl Part {
    /// The ids of the call.
    pub(super) fn call(&self) -> CallRef {
        match self {
            Self::Approved(call, _)
            | Self::Rejected(call, _)
            | Self::Hidden(call)
            | Self::Deferred(call) => CallRef::of(call),
            Self::Known { call, .. } => call.clone(),
        }
    }
}

/// Compares the answers with the record and takes what is complete out of it.
///
/// # Errors
///
/// Two answers contradict each other, or the record is damaged. Then the record does not change.
pub(crate) fn decide(record: &mut Approvals, answers: &[Answer<'_>]) -> Result<Decision> {
    let mut next = record.clone();
    let decision = decide_on(&mut next, answers)?;
    *record = next;
    Ok(decision)
}

fn decide_on(record: &mut Approvals, answers: &[Answer<'_>]) -> Result<Decision> {
    check_ids(&record.pending)?;
    let mut decision = Decision::default();
    let mut done = Vec::new();
    if let Some(pause) = &mut record.pause {
        let used = stage(pause, &record.pending, answers)?;
        let place = used.iter().max().copied().unwrap_or(END);
        decision.used = used;
        if pause.items.iter().any(Item::is_open) {
            decision.waiting = Some(Vec::new());
            return Ok(decision);
        }
        if let Some(pause) = record.pause.take() {
            done = take_pause(pause, place, record, &mut decision);
        }
    }
    let bound = bind_all(&record.pending, answers, &mut decision);
    let bound = done.into_iter().chain(bound).collect();
    if let Some(waiting) = release_groups(record, bound, &mut decision)? {
        return Ok(Decision {
            waiting: Some(waiting),
            ..Decision::default()
        });
    }
    let mut parts = decision.units.iter().flat_map(|unit| &unit.parts);
    if parts.any(|part| matches!(part, Part::Approved(..) | Part::Rejected(..))) {
        decision.rest.clone_from(&record.pending);
    }
    decision.units.sort_by_key(|unit| unit.place);
    Ok(decision)
}

/// The place of work that needs no answer of this input.
const END: Place = (usize::MAX, 0);

/// A decision with its place in the input.
type Placed = (Place, Bound);

fn check_ids(pending: &[Content]) -> Result<()> {
    let mut seen = HashSet::new();
    match pending.iter().map(request_id).find(|id| !seen.insert(*id)) {
        Some(id) => {
            let text = format!("Duplicate pending approval request id '{id}'.");
            Err(Error::new(ErrorKind::Storage, text))
        }
        None => Ok(()),
    }
}

/// Opens a complete batch. The decisions of its items go on to its group.
fn take_pause(
    pause: Pause,
    place: Place,
    record: &mut Approvals,
    decision: &mut Decision,
) -> Vec<Placed> {
    let (mut decisions, mut parts) = (Vec::new(), Vec::new());
    let mut order = pause.function_call_order;
    let mut items = Vec::new();
    for item in pause.items {
        let source = item.request.as_ref().or(item.response.as_ref());
        let call = source.map_or_default(|source| CallRef::of(call_in(source).unwrap_or(source)));
        items.push(call.clone());
        match (item.kind, item.response) {
            (ItemKind::Approval, Some(response)) => {
                decisions.extend(Bound::from_saved(&response).map(|bound| (place, bound)));
            }
            (ItemKind::Host | ItemKind::Result, Some(response)) => {
                let (request, mut result) = (item.request.map(Box::new), response);
                give_id(&mut result, call.id.as_deref());
                parts.push(Part::Known {
                    call,
                    request,
                    result,
                });
            }
            (_, None) => {}
        }
    }
    let deferred = pause.deferred_function_calls.into_iter();
    parts.extend(deferred.map(Part::Deferred));
    decision.saved_input = pause.messages;
    // The group of the batch has the order of all calls. It takes the results of the host too.
    let ids: Vec<&str> = decisions
        .iter()
        .map(|(_, bound)| bound.request_id.as_str())
        .collect();
    let mut groups = record.groups.iter();
    let group = groups.find(|group| {
        let mut visible = group.approval_request_ids.iter();
        visible.any(|id| ids.contains(&id.as_str()))
    });
    if order.is_empty() {
        order = group.map_or_else(|| items.clone(), |group| group.function_call_order.clone());
    }
    if group.is_none() && !ids.is_empty() {
        // A record without the group still says which calls belong together.
        let ids = ids.iter().map(|id| (*id).to_owned()).collect();
        record.groups.push(Group::new(ids, Vec::new(), items));
    }
    if !parts.is_empty() {
        in_order(&mut parts, &order);
        decision.units.push(Unit { place, parts });
    }
    decisions
}

/// Binds each decision of a person. The first one for a request counts, and a later one is only a copy.
fn bind_all(pending: &[Content], answers: &[Answer<'_>], decision: &mut Decision) -> Vec<Placed> {
    let mut bound = Vec::new();
    for answer in answers {
        let Some(body) = answer.content.as_approval_response() else {
            continue;
        };
        if let Some(found) = bind(pending, answer.content) {
            bound.push((answer.place, found));
            continue;
        }
        let call_id = call_in(answer.content).and_then(Content::as_function_call);
        let call_id = call_id.map(|call| call.call_id.as_str());
        let has_request = pending.iter().any(|request| {
            let call = call_in(request).and_then(Content::as_function_call);
            request_id(request) == body.id
                || call.is_some_and(|call| {
                    call.id.as_deref() == Some(&body.id) || Some(call.call_id.as_str()) == call_id
                })
        });
        decision.refused.push(Refused {
            place: answer.place,
            id: body.id.clone(),
            has_request,
        });
    }
    bound
}

/// Gives the decisions to their groups and takes out what is complete. The answer is what the caller must still decide.
fn release_groups(
    record: &mut Approvals,
    bound: Vec<Placed>,
    decision: &mut Decision,
) -> Result<Option<Vec<Content>>> {
    let mut first: HashMap<String, Placed> = HashMap::new();
    for (place, bound) in bound {
        first
            .entry(bound.request_id.clone())
            .or_insert((place, bound));
    }
    let mut is_waiting = false;
    let mut decided = HashSet::new();
    for group in &mut record.groups {
        let mut known: HashSet<String> = group
            .approval_responses
            .iter()
            .filter_map(|response| Bound::from_saved(response).map(|bound| bound.request_id))
            .collect();
        for id in &group.approval_request_ids {
            if let Some((_, bound)) = first.get(id)
                && known.insert(id.clone())
            {
                group.approval_responses.push(bound.response.clone());
            }
        }
        let is_complete = group
            .approval_request_ids
            .iter()
            .all(|id| known.contains(id));
        is_waiting |= !known.is_empty() && !is_complete;
        for id in group
            .approval_request_ids
            .iter()
            .filter(|id| !known.contains(*id))
        {
            let mut pending = record.pending.iter();
            if !known.is_empty() && !pending.any(|request| request_id(request) == id) {
                return Err(Error::new(
                    ErrorKind::Storage,
                    "An incomplete approval batch is missing one or more pending approval requests.",
                ));
            }
        }
        decided.extend(known);
    }
    if is_waiting {
        let pending = record.pending.iter();
        let open = pending.filter(|request| !decided.contains(request_id(request)));
        return Ok(Some(open.cloned().collect()));
    }
    let (open, complete) = std::mem::take(&mut record.groups)
        .into_iter()
        .partition(|group: &Group| group.approval_responses.is_empty());
    record.groups = open;
    let mut taken = HashSet::new();
    for group in complete {
        let place = group
            .approval_request_ids
            .iter()
            .filter_map(|id| first.get(id));
        let place = place.map(|(place, _)| *place).max().unwrap_or(END);
        taken.extend(group.approval_request_ids.iter().cloned());
        decision.saved_input.extend_from_slice(&group.messages);
        release_group(&group, place, decision);
    }
    release_others(&record.pending, &mut taken, first, decision);
    let pending = &mut record.pending;
    pending.retain(|request| !taken.contains(request_id(request)));
    Ok(None)
}

fn release_group(group: &Group, place: Place, decision: &mut Decision) {
    let responses = group.approval_responses.iter();
    let mut parts: Vec<Part> = responses.filter_map(part_of).collect();
    let hidden = group.approval_requests.iter().filter_map(call_in);
    parts.extend(hidden.cloned().map(Part::Hidden));
    // The results of the host for the same answer of the model.
    let host = decision.units.iter().position(|unit| {
        let mut parts = unit.parts.iter();
        parts.any(|part| group.function_call_order.contains(&part.call()))
    });
    let host = host.map(|index| decision.units.swap_remove(index));
    let place = host.as_ref().map_or(place, |unit| unit.place.max(place));
    parts.extend(host.into_iter().flat_map(|unit| unit.parts));
    in_order(&mut parts, &group.function_call_order);
    decision.units.push(Unit { place, parts });
}

/// Requests without a group: changed arguments, and tools of the service.
fn release_others(
    pending: &[Content],
    taken: &mut HashSet<String>,
    mut first: HashMap<String, Placed>,
    decision: &mut Decision,
) {
    for request in pending {
        let id = request_id(request);
        if taken.contains(id) {
            continue;
        }
        let Some((place, bound)) = first.remove(id) else {
            continue;
        };
        taken.insert(id.to_owned());
        if is_hosted_approval(request) {
            decision.hosted.insert(place, bound.response);
        } else if let Some(part) = part_of(&bound.response) {
            let parts = vec![part];
            decision.units.push(Unit { place, parts });
        }
    }
}

fn part_of(response: &Content) -> Option<Part> {
    let bound = Bound::from_saved(response)?;
    let call = bound.call()?.clone();
    Some(if bound.is_yes() {
        Part::Approved(call, bound.request_id)
    } else {
        Part::Rejected(call, bound.request_id)
    })
}

/// Sorts by the place of the call in the answer of the model: by the framework id first, then by the `call_id`.
fn in_order(parts: &mut [Part], order: &[CallRef]) {
    let mut by_id = HashMap::new();
    let mut by_call: HashMap<&str, usize> = HashMap::new();
    for (place, call) in order.iter().enumerate() {
        if let Some(id) = call.id.as_deref() {
            by_id.insert(id, place);
        }
        if let Some(call_id) = call.call_id.as_deref() {
            by_call.entry(call_id).or_insert(place);
        }
    }
    parts.sort_by_key(|part| {
        let own = part.call();
        let place = own.id.as_deref().and_then(|id| by_id.get(id));
        let place = place.or_else(|| by_call.get(own.call_id.as_deref()?));
        place.copied().unwrap_or(usize::MAX)
    });
}
