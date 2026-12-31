//! Changes the messages for the model. The messages of the caller and of a history stay as they are: a changed one is a copy.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::keys;
use agent_framework_core::transcript::{Entry, Origin, Transcript};
use agent_framework_core::types::{Content, ContentKind, Message, Role};

use super::correlate::{Correlation, Kind, Occurrence, Place, correlate};
use super::decide::{Decision, Part, Unit};
use super::mixed::is_copy;
use super::state::{CallRef, call_in};
use super::store::json_of;
use crate::contents::is_hosted_approval;
use crate::fold::by_role;
use crate::recovery::Counted;

/// What changes in a conversation.
#[derive(Debug, Default)]
pub(crate) struct Rewrite {
    /// Parts that go.
    pub(crate) drops: HashSet<Place>,
    /// Parts that get another value.
    pub(crate) changes: HashMap<Place, Content>,
    /// New parts before the message with this number.
    pub(crate) inserts: Vec<(usize, Vec<Content>)>,
    /// For each unit of the decision: the calls that the conversation does not have. The caller can lose an answer of the model, or
    /// send only its decision.
    pub(crate) missing_calls: Vec<Vec<Content>>,
    /// Input of an earlier run, before the first message of this input.
    pub(crate) saved_input: Vec<Message>,
}

impl Rewrite {
    /// Says which parts of the input go because of a decision: answers, results that are for the batch, and results that only
    /// pretend that a call had run.
    pub(crate) fn of(decision: &Decision, entries: &[Entry], found: &Correlation<'_>) -> Self {
        let mut rewrite = Self {
            drops: decision.used.clone(),
            changes: decision.hosted.clone(),
            saved_input: decision.saved_input.clone(),
            ..Self::default()
        };
        for (place, _, content) in parts(entries) {
            if content.as_approval_response().is_some() && !rewrite.changes.contains_key(&place) {
                rewrite.drops.insert(place);
            }
        }
        let mut decided: HashMap<String, HashSet<Option<String>>> = HashMap::new();
        for part in decision.units.iter().flat_map(|unit| &unit.parts) {
            match part {
                Part::Known { call, result, .. } => {
                    rewrite.drops.extend(replay(call, result, entries, found));
                }
                Part::Approved(call, _)
                | Part::Rejected(call, _)
                | Part::Hidden(call)
                | Part::Deferred(call) => {
                    let call = CallRef::of(call);
                    let own = call.id.as_deref().and_then(|id| found.with_id(id));
                    rewrite
                        .drops
                        .extend(own.into_iter().flat_map(|own| &own.results));
                    decided
                        .entry(call.call_id.unwrap_or_default())
                        .or_default()
                        .insert(call.id);
                }
            }
        }
        rewrite.drops.extend(claims(&decided, entries, found));
        rewrite.missing_calls = missing_calls(&decision.units, entries, found);
        rewrite
    }

    /// Makes the new conversation.
    pub(crate) fn apply(self, conversation: &mut Transcript) {
        let entries = std::mem::take(conversation.entries_mut());
        let mut inserts = self.inserts.into_iter().peekable();
        let is_input = |entry: &Entry| entry.origin == Origin::Input;
        // The caller can bring the same message again. Most conversations have nothing that waited.
        let mut known: Counted = if self.saved_input.is_empty() {
            Counted::default()
        } else {
            let input = entries.iter().filter(|entry| is_input(entry));
            input.map(|entry| json_of(&entry.message)).collect()
        };
        let mut saved = self
            .saved_input
            .into_iter()
            .filter(|message| !known.take(&json_of(message)));
        for (number, mut entry) in entries.into_iter().enumerate() {
            // The results come first: a service has the calls directly before them.
            let here = std::iter::from_fn(|| inserts.next_if(|(place, _)| *place <= number));
            push_new(
                conversation,
                here.flat_map(|(_, contents)| contents).collect(),
            );
            if is_input(&entry) {
                for message in saved.by_ref() {
                    conversation.push(message, Origin::Input);
                }
            }
            let has_change = (0..entry.message.contents.len()).any(|part| {
                let place = (number, part);
                self.drops.contains(&place) || self.changes.contains_key(&place)
            });
            if has_change {
                let mut message = Message::clone(&entry.message);
                let contents = std::mem::take(&mut message.contents)
                    .into_iter()
                    .enumerate();
                message.contents = contents
                    .filter(|(part, _)| !self.drops.contains(&(number, *part)))
                    .map(|(part, content)| {
                        self.changes
                            .get(&(number, part))
                            .cloned()
                            .unwrap_or(content)
                    })
                    .collect();
                if message.contents.is_empty() {
                    continue;
                }
                entry.message = Arc::new(message);
            }
            conversation.entries_mut().push(entry);
        }
        push_new(
            conversation,
            inserts.flat_map(|(_, contents)| contents).collect(),
        );
        for message in saved {
            conversation.push(message, Origin::Input);
        }
    }
}

fn push_new(conversation: &mut Transcript, contents: Vec<Content>) {
    for (role, contents) in by_role(contents) {
        conversation.push(Message::new(role, contents), Origin::Run);
    }
}

/// All parts of a conversation.
pub(crate) fn parts(entries: &[Entry]) -> impl Iterator<Item = (Place, &Entry, &Content)> {
    entries.iter().enumerate().flat_map(|(number, entry)| {
        let contents = entry.message.contents.iter().enumerate();
        contents.map(move |(part, content)| ((number, part), entry, content))
    })
}

pub(crate) fn at(entries: &[Entry], place: Place) -> Option<(&Entry, &Content)> {
    let entry = entries.get(place.0)?;
    Some((entry, entry.message.contents.get(place.1)?))
}

/// One copy of a result of the host that a history brought. The result comes with its batch, so the model must not see it twice.
/// It has no call, or it is the second result of an older call with the same `call_id`. More than one copy can be from older calls.
fn replay(
    call: &CallRef,
    result: &Content,
    entries: &[Entry],
    found: &Correlation<'_>,
) -> Option<Place> {
    let own = call.id.as_deref().and_then(|id| found.with_id(id));
    let own = own.into_iter().flat_map(|own| &own.results);
    let same = found
        .occurrences
        .iter()
        .filter(|other| Some(other.call_id) == call.call_id.as_deref());
    let second = same.flat_map(|other| other.results.iter().skip(1));
    let mut places = own.chain(&found.unowned).chain(second).copied();
    places.find(|place| {
        let known = at(entries, *place);
        known.is_some_and(|(entry, content)| {
            entry.origin != Origin::Input && is_copy(content, result)
        })
    })
}

/// Results of the caller for calls that a person just decided, when the conversation does not have the call or has too many
/// results for it. No such call has run.
fn claims(
    decided: &HashMap<String, HashSet<Option<String>>>,
    entries: &[Entry],
    found: &Correlation<'_>,
) -> Vec<Place> {
    let extra = found
        .occurrences
        .iter()
        .flat_map(|call| call.results.iter().skip(1));
    let places = found.unowned.iter().chain(extra).copied();
    places
        .filter(|place| {
            let Some((entry, content)) = at(entries, *place) else {
                return false;
            };
            let call = CallRef::of(content);
            let calls = call.call_id.and_then(|call_id| decided.get(&call_id));
            entry.origin == Origin::Input
                && calls.is_some_and(|calls| call.id.is_none() || calls.contains(&call.id))
        })
        .collect()
}

/// A result without its call is an error for each service. The record has the call.
fn missing_calls(units: &[Unit], entries: &[Entry], found: &Correlation<'_>) -> Vec<Vec<Content>> {
    // An older call with the same `call_id` has its result from a history. The caller cannot answer the calls of the record.
    let is_older = |call: &Occurrence<'_>| {
        let mut results = call.results.iter().filter_map(|place| at(entries, *place));
        call.id.is_none() && results.any(|(entry, _)| entry.origin != Origin::Input)
    };
    let shown = found.occurrences.iter();
    let shown = shown.filter(|call| !call.calls.is_empty() || !call.requests.is_empty());
    let shown = shown.filter(|call| !is_older(call));
    let shown: HashSet<(Option<&str>, &str)> = shown.map(|call| (call.id, call.call_id)).collect();
    let missing = |part: &Part| {
        let call = match part {
            Part::Approved(call, _)
            | Part::Rejected(call, _)
            | Part::Hidden(call)
            | Part::Deferred(call) => call,
            Part::Known { request, .. } => request.as_deref()?,
        };
        let body = call.as_function_call()?;
        // A history of another program can lose the framework id.
        let is_shown = [body.id.as_deref(), None]
            .iter()
            .any(|id| shown.contains(&(*id, body.call_id.as_str())));
        let mut call = call.clone();
        call.user_input_request = false;
        (!is_shown).then_some(call)
    };
    let units = units.iter();
    units
        .map(|unit| unit.parts.iter().filter_map(missing).collect())
        .collect()
}

/// The conversation as a model may see it: no request that a person answered, no open call of a batch that waits, no half of a
/// pair of a call and its result in a history, and each call and its result once.
pub(crate) fn clean(conversation: &mut Transcript) {
    let entries = conversation.entries();
    let is_about_approval = |content: &Content| {
        content.as_approval_request().is_some() || content.as_approval_response().is_some()
    };
    let mut ids = HashSet::new();
    let calls = parts(entries).filter_map(|(_, _, content)| content.as_function_call());
    let has_copy = calls
        .filter_map(|call| call.id.as_deref())
        .any(|id| !ids.insert(id));
    let has_work = has_copy || parts(entries).any(|(_, _, content)| is_about_approval(content));
    if !has_work && !has_wrong_pair(entries) {
        return;
    }
    let found = correlate(entries.iter().map(|entry| &*entry.message));
    let mut rewrite = Rewrite::default();
    rewrite.drops.extend(lost_results(entries, &found.unowned));
    let mut waiting = HashSet::new();
    let mut left = HashSet::new();
    for call in &found.occurrences {
        // A call can go to the host in a later run, when its tool changed. Then a history has it two times before its result. Behind
        // the result, a call with the same id is a new one of a provider that uses its ids again.
        let copies = call.calls.iter().skip(1);
        let end = call.results.first();
        rewrite
            .drops
            .extend(copies.filter(|copy| end.is_none_or(|end| *copy < end)));
        rewrite.drops.extend(repeated_results(call, entries));
        let is_answered =
            call.is_closed || (call.kind == Kind::Hosted && !call.responses.is_empty());
        if is_left_open(call, entries) {
            rewrite.drops.extend(&call.calls);
            left.extend(call.calls.iter().map(|place| place.0));
        }
        if call.requests.is_empty() || (call.kind == Kind::Hosted && is_answered) {
            continue;
        }
        if is_answered {
            finish_request(call, entries, &mut rewrite);
        } else {
            rewrite
                .drops
                .extend(call.requests.iter().chain(&call.calls));
            waiting.extend(call.requests.iter().chain(&call.calls).map(|place| place.0));
        }
    }
    for (place, _, content) in parts(entries) {
        let is_local = !is_hosted_approval(content);
        if content.as_approval_response().is_some() && is_local {
            rewrite.drops.insert(place);
        }
    }
    for call in found.occurrences.iter().filter(|call| !call.is_closed) {
        rewrite
            .drops
            .extend(call.calls.iter().filter(|place| waiting.contains(&place.0)));
    }
    let open = found
        .occurrences
        .iter()
        .filter(|call| !call.requests.is_empty() && !call.is_closed);
    let open: HashSet<&str> = open.map(|call| call.call_id).collect();
    for (place, _, content) in parts(entries).filter(|(place, ..)| waiting.contains(&place.0)) {
        if let ContentKind::McpCall(call) = &content.kind
            && open.contains(call.call_id.as_str())
        {
            rewrite.drops.insert(place);
        }
    }
    waiting.extend(left);
    hide_reasoning(entries, &waiting, &mut rewrite);
    drop(found);
    rewrite.apply(conversation);
}

/// True when a history can have a call without its result, a result without its call, or a result twice. It is fast, because most
/// conversations have none.
fn has_wrong_pair(entries: &[Entry]) -> bool {
    #[derive(Default)]
    struct Count {
        calls: usize,
        results: usize,
        /// Calls of a history that have no result so far.
        open: usize,
    }
    let mut counts: HashMap<&str, Count> = HashMap::new();
    for (_, entry, content) in parts(entries) {
        if let Some(call) = content.as_function_call() {
            let count = counts.entry(&call.call_id).or_default();
            count.calls += 1;
            count.open += usize::from(is_of_history(entry));
        } else if let Some(result) = content.as_function_result() {
            match counts.get_mut(result.call_id.as_str()) {
                Some(count) => {
                    count.results += 1;
                    count.open = count.open.saturating_sub(1);
                }
                None if is_stored(entry) => return true,
                None => {}
            }
        }
    }
    let mut counts = counts.values();
    counts.any(|count| count.open > 0 || count.results > count.calls)
}

/// Results of a history without their calls. A run that ended before its save can leave them: the person approves the calls later, and
/// then only the results are new. The session also gives results alone, but there a service has the calls.
fn lost_results<'a>(
    entries: &'a [Entry],
    unowned: &'a [Place],
) -> impl Iterator<Item = Place> + 'a {
    // The service itself can have run a call. Such a call is not in the correlation.
    let mut calls: HashMap<&str, Place> = HashMap::new();
    for (place, _, content) in parts(entries) {
        if let Some(call) = content.as_function_call() {
            calls.entry(&call.call_id).or_insert(place);
        }
    }
    unowned.iter().copied().filter(move |place| {
        at(entries, *place).is_some_and(|(entry, content)| {
            let result = content.as_function_result();
            let call = result.and_then(|result| calls.get(result.call_id.as_str()));
            is_stored(entry) && call.is_none_or(|call| call > place)
        })
    })
}

/// A history has the call, and nobody has its result: the call waits for a person or for the host, or nobody answered it. A service
/// refuses a request with such a call. A history that is saved after each model call does not have the request for the approval, and
/// the session forgets a request when a newer one comes. So only the missing result counts here.
fn is_left_open(call: &Occurrence<'_>, entries: &[Entry]) -> bool {
    let mut calls = call.calls.iter().filter_map(|place| at(entries, *place));
    !call.is_closed
        && !call.is_hosted
        && call.requests.is_empty()
        && !call.calls.is_empty()
        && calls.all(|(entry, _)| is_of_history(entry))
}

fn is_of_history(entry: &Entry) -> bool {
    matches!(entry.origin, Origin::History(_))
}

/// A message of a history, and not one that a failed run left in the session.
fn is_stored(entry: &Entry) -> bool {
    matches!(&entry.origin, Origin::History(id) if **id != *keys::SETTLEMENT)
}

/// A caller can send its result again, for example after a broken connection. A service refuses a second one, so the one of the history
/// counts. Messages that the caller keeps itself stay as they are.
fn repeated_results<'a>(call: &'a Occurrence<'_>, entries: &[Entry]) -> &'a [Place] {
    let Some((first, copies)) = call.results.split_first() else {
        return &[];
    };
    let is_old = entries.get(first.0).is_some_and(is_of_history);
    // A provider that uses its ids again can have a new call behind the result.
    let has_new_call = call.calls.iter().any(|call| call > first);
    let is_same_message = copies.iter().any(|copy| copy.0 == first.0);
    if is_old && !has_new_call && !is_same_message {
        copies
    } else {
        &[]
    }
}

/// The request goes. When the conversation has no copy of the call, the call takes the place of the first request.
fn finish_request(call: &Occurrence<'_>, entries: &[Entry], rewrite: &mut Rewrite) {
    let mut requests = call.requests.iter().copied();
    if call.calls.is_empty()
        && let Some(first) = requests.next()
        && let Some(inner) = at(entries, first).and_then(|(_, request)| call_in(request))
    {
        rewrite.changes.insert(first, inner.clone());
    }
    rewrite.drops.extend(requests);
}

/// Reasoning belongs to the calls behind it. When all calls of a message wait, their reasoning waits too, also the one in the
/// messages directly before.
fn hide_reasoning(entries: &[Entry], waiting: &HashSet<usize>, rewrite: &mut Rewrite) {
    let is_reasoning = |content: &Content| content.as_reasoning().is_some();
    let is_call = |content: &Content| {
        matches!(
            content.kind,
            ContentKind::FunctionCall(_) | ContentKind::McpCall(_)
        )
    };
    let mut is_hidden = false;
    for (number, entry) in entries.iter().enumerate().rev() {
        let contents = &entry.message.contents;
        let is_only_reasoning = entry.message.role == Role::ASSISTANT
            && !contents.is_empty()
            && contents.iter().all(is_reasoning);
        if waiting.contains(&number) {
            let mut calls = (0..)
                .zip(contents)
                .filter(|(_, content)| is_call(content))
                .peekable();
            is_hidden = calls.peek().is_some()
                && calls.all(|(part, _)| rewrite.drops.contains(&(number, part)));
        } else {
            is_hidden &= is_only_reasoning;
        }
        if is_hidden {
            let reasoning = (0..)
                .zip(contents)
                .filter(|(_, content)| is_reasoning(content));
            rewrite
                .drops
                .extend(reasoning.map(|(part, _)| (number, part)));
        }
    }
}
