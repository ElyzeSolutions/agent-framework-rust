//! Finds out which request, decision and result belong to which call in a conversation.
//!
//! A provider can use a `call_id` many times, so a map from `call_id` to a call would mix old and new calls. One pass over the
//! conversation keeps the open calls instead, and each step looks at few of them: the work is linear.
//!
//! This knowledge cleans the conversation. It never allows a call.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};

use agent_framework_core::types::{Content, ContentKind, Message, Role};

use super::state::{call_in, request_id};
use crate::contents::{id_of, is_hosted_approval, is_hosted_call};

/// The place of a part: its message, and its place in the message.
pub(crate) type Place = (usize, usize);

/// Who answers a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The loop.
    Plain,
    /// The caller.
    Host,
    /// The loop, after a person decided.
    Approval,
    /// The service, after a person decided.
    Hosted,
}

/// One call in the conversation, with all parts that belong to it.
#[derive(Debug)]
pub(crate) struct Occurrence<'a> {
    pub(crate) kind: Kind,
    /// The framework id.
    pub(crate) id: Option<&'a str>,
    pub(crate) call_id: &'a str,
    /// The batch of pauses. A batch can have more than one message.
    pub(crate) batch: Option<usize>,
    turn: usize,
    /// The service runs the call.
    is_hosted: bool,
    pub(crate) calls: Vec<Place>,
    pub(crate) requests: Vec<Place>,
    pub(crate) responses: Vec<Place>,
    /// The first one closes the call. The others are copies.
    pub(crate) results: Vec<Place>,
    /// The last request has a decision.
    is_decided: bool,
    pub(crate) is_closed: bool,
}

/// The calls of a conversation.
#[derive(Debug, Default)]
pub(crate) struct Correlation<'a> {
    pub(crate) occurrences: Vec<Occurrence<'a>>,
    /// Results that belong to no call here.
    pub(crate) unowned: Vec<Place>,
    /// The latest call with a framework id.
    by_id: HashMap<&'a str, usize>,
    /// The latest call with a request id.
    by_request: HashMap<&'a str, usize>,
    /// The calls without a result for each `call_id`. The first one gets the next result without an id.
    open: HashMap<&'a str, BTreeSet<Rank>>,
    last_closed: HashMap<&'a str, usize>,
    batch: Option<usize>,
    batches: usize,
    /// A number for the calls between two answers.
    turn: usize,
    has_answer: bool,
}

/// The newest calls first, then the calls of the host, then the calls that may have run.
type Rank = (Reverse<usize>, u8, usize);

/// Reads a conversation from its first message to its last one.
pub(crate) fn correlate<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Correlation<'a> {
    let mut found = Correlation::default();
    for (message_place, message) in messages.into_iter().enumerate() {
        // An input of the user ends a batch of pauses, with or without answers in it.
        if message.role == Role::USER {
            found.batch = None;
            found.has_answer = true;
        }
        for (part, content) in message.contents.iter().enumerate() {
            found.read(content, (message_place, part));
        }
    }
    found
}

impl<'a> Correlation<'a> {
    /// The call with this framework id.
    pub(crate) fn with_id(&self, id: &str) -> Option<&Occurrence<'a>> {
        self.occurrences.get(*self.by_id.get(id)?)
    }

    /// True when the request that this answer names comes again behind the answer. The answer was for an older round.
    pub(crate) fn is_outdated(&self, answer: Place, request: &str) -> bool {
        let index = self.by_request.get(request);
        let index = index.or_else(|| self.by_id.get(request)).copied();
        let call = index.and_then(|index| self.occurrences.get(index));
        let last = call.and_then(|call| call.requests.iter().max());
        last.is_some_and(|last| *last > answer)
    }

    fn read(&mut self, content: &'a Content, place: Place) {
        match &content.kind {
            ContentKind::FunctionCall(call) if !call.informational_only => {
                self.call(content, place);
            }
            ContentKind::ApprovalRequest(_) => self.request(content, place),
            ContentKind::ApprovalResponse(_) => self.response(content, place),
            ContentKind::FunctionResult(result) => {
                self.result(&result.call_id, result.id.as_deref(), place);
            }
            _ => {}
        }
    }

    fn call(&mut self, content: &'a Content, place: Place) {
        let Some(body) = content.as_function_call() else {
            return;
        };
        let id = body.id.as_deref();
        let kind = if content.user_input_request {
            Kind::Host
        } else {
            Kind::Plain
        };
        let known = id.and_then(|id| self.by_id.get(id)).copied();
        let known = known.filter(|index| {
            let known = self.occurrences.get(*index);
            // After the decision, the tool itself can ask the host. That ends the approval.
            known.is_some_and(|known| !(kind == Kind::Host && known.is_decided))
        });
        if let Some(index) = known {
            let batch = (kind == Kind::Host).then(|| self.current_batch());
            self.change(index, |known| {
                known.calls.push(place);
                if known.kind == Kind::Plain && !known.is_closed && batch.is_some() {
                    known.kind = Kind::Host;
                    known.batch = batch;
                }
            });
            return;
        }
        if kind == Kind::Host {
            self.close_decided(&body.call_id, id);
        }
        let batch = (kind == Kind::Host).then(|| self.current_batch());
        let index = self.add(kind, id, &body.call_id, batch);
        if let Some(call) = self.occurrences.get_mut(index) {
            call.is_hosted = is_hosted_call(content);
            call.calls.push(place);
        }
    }

    /// A pause of a tool that a person had approved is the end of this approval.
    fn close_decided(&mut self, call_id: &'a str, id: Option<&str>) {
        let decided = self.open.get(call_id).into_iter().flatten();
        let mut decided = decided.map(|(_, _, index)| *index).filter(|index| {
            let call = self.occurrences.get(*index);
            call.is_some_and(|call| call.is_decided && (id.is_none() || call.id == id))
        });
        if let Some(index) = decided.next() {
            self.close(index);
        }
    }

    fn request(&mut self, content: &'a Content, place: Place) {
        let Some(call) = call_in(content) else {
            return;
        };
        let body = call.as_function_call();
        let (id, call_id) = (id_of(call), body.map_or("", |body| body.call_id.as_str()));
        let request = request_id(content);
        let is_hosted = is_hosted_approval(content);
        let known = self.by_request.get(request).copied();
        let known = known.or_else(|| id.and_then(|id| self.by_id.get(id)).copied());
        let known = known.or_else(|| self.newest_plain(call_id, is_hosted));
        let known = known.filter(|index| {
            let known = self.occurrences.get(*index);
            known.is_some_and(|known| !known.is_closed && known.call_id == call_id)
        });
        let batch = self.current_batch();
        let kind = if is_hosted {
            Kind::Hosted
        } else {
            Kind::Approval
        };
        let index = known.unwrap_or_else(|| self.add(kind, id, call_id, Some(batch)));
        self.change(index, |call| {
            call.kind = kind;
            call.batch = Some(batch);
            call.requests.push(place);
            // A new request for the same call takes back the old decision.
            call.is_decided = false;
        });
        self.by_request.insert(request, index);
    }

    /// The newest open call without a request. A request without a framework id can only belong to it.
    /// A request of the service belongs to a call of the service.
    fn newest_plain(&self, call_id: &str, is_hosted: bool) -> Option<usize> {
        let mut open = self.open.get(call_id)?.iter().map(|(_, _, index)| *index);
        open.find(|index| {
            let call = self.occurrences.get(*index);
            call.is_some_and(|call| call.kind == Kind::Plain && call.is_hosted == is_hosted)
        })
    }

    fn response(&mut self, content: &'a Content, place: Place) {
        let Some(body) = content.as_approval_response() else {
            return;
        };
        let call = body.function_call.as_deref();
        let id = call.and_then(id_of);
        let known = self.by_request.get(body.id.as_str());
        let known = known.or_else(|| self.by_id.get(body.id.as_str()));
        let known = known.or_else(|| self.by_id.get(id?)).copied();
        let index = known.unwrap_or_else(|| {
            let kind = if is_hosted_approval(content) {
                Kind::Hosted
            } else {
                Kind::Approval
            };
            let call = call.and_then(Content::as_function_call);
            let index = self.add(kind, id, call.map_or("", |call| &call.call_id), None);
            self.by_request.insert(&body.id, index);
            index
        });
        self.change(index, |call| {
            call.responses.push(place);
            call.is_decided = true;
        });
        self.end_batch_of(index);
    }

    fn result(&mut self, call_id: &'a str, id: Option<&'a str>, place: Place) {
        let exact = id.and_then(|id| self.by_id.get(id)).copied();
        let exact = exact.filter(|index| {
            let call = self.occurrences.get(*index);
            call.is_some_and(|call| call.call_id == call_id)
        });
        let index = exact.or_else(|| self.next_open(call_id, id));
        let Some(index) = index.or_else(|| self.last_closed.get(call_id).copied()) else {
            self.unowned.push(place);
            return;
        };
        if let Some(call) = self.occurrences.get_mut(index) {
            call.results.push(place);
        }
        self.close(index);
        self.end_batch_of(index);
    }

    /// The call that a result without a match by id answers. A result with an id is not for a call of the host with another id.
    fn next_open(&self, call_id: &str, id: Option<&str>) -> Option<usize> {
        let mut open = self.open.get(call_id)?.iter().filter(|(_, _, index)| {
            let call = self.occurrences.get(*index);
            call.is_some_and(|call| id.is_none() || call.kind != Kind::Host || call.id.is_none())
        });
        open.next().map(|(_, _, index)| *index)
    }

    fn add(
        &mut self,
        kind: Kind,
        id: Option<&'a str>,
        call_id: &'a str,
        batch: Option<usize>,
    ) -> usize {
        if std::mem::take(&mut self.has_answer) {
            self.turn += 1;
        }
        let index = self.occurrences.len();
        let call = Occurrence {
            kind,
            id,
            call_id,
            batch,
            turn: self.turn,
            is_hosted: false,
            calls: Vec::new(),
            requests: Vec::new(),
            responses: Vec::new(),
            results: Vec::new(),
            is_decided: false,
            is_closed: false,
        };
        self.open
            .entry(call_id)
            .or_default()
            .insert(rank(&call, index));
        self.occurrences.push(call);
        if let Some(id) = id {
            self.by_id.insert(id, index);
        }
        index
    }

    /// Changes a call and its place among the open ones.
    fn change(&mut self, index: usize, change: impl FnOnce(&mut Occurrence<'a>)) {
        let Some(call) = self.occurrences.get_mut(index) else {
            return;
        };
        let before = rank(call, index);
        change(call);
        let after = rank(call, index);
        if before != after
            && let Some(open) = self.open.get_mut(call.call_id)
            && open.remove(&before)
        {
            open.insert(after);
        }
    }

    fn close(&mut self, index: usize) {
        let Some(call) = self.occurrences.get_mut(index) else {
            return;
        };
        if std::mem::replace(&mut call.is_closed, true) {
            return;
        }
        let rank = rank(call, index);
        if let Some(open) = self.open.get_mut(call.call_id) {
            open.remove(&rank);
        }
        self.last_closed.insert(call.call_id, index);
    }

    fn current_batch(&mut self) -> usize {
        *self.batch.get_or_insert_with(|| {
            self.batches += 1;
            self.batches
        })
    }

    /// The first answer ends the batch: a later request is not a part of it.
    fn end_batch_of(&mut self, index: usize) {
        self.has_answer = true;
        let batch = self.occurrences.get(index).and_then(|call| call.batch);
        if batch.is_some() && batch == self.batch {
            self.batch = None;
        }
    }
}

fn rank(call: &Occurrence<'_>, index: usize) -> Rank {
    let order = match call.kind {
        Kind::Host => 0,
        Kind::Plain => 1,
        Kind::Approval | Kind::Hosted if call.is_decided => 1,
        Kind::Approval | Kind::Hosted => 2,
    };
    (Reverse(call.turn), order, index)
}
