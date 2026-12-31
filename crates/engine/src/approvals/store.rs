//! Writes into the session what waits for a person or for the host. The caller sees a request only after the session has it.

use std::collections::HashSet;

use agent_framework_core::transcript::{Entry, Origin};
use agent_framework_core::types::{
    ChatResponse, Content, ContentKind, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{Session, keys};

use super::correlate::Place;
use super::mixed::is_copy;
use super::state::{Approvals, CallRef, Group, Item, ItemKind, Pause, call_in, request_id};
use crate::contents::{is_hosted_approval, is_result};
use crate::recovery::Counted;
use crate::run::Run;

/// The calls of a batch that could run and wait for others. The caller gets no request for them.
#[derive(Debug, Default)]
pub(crate) struct Held {
    /// Requests that nobody has to answer. They run after the decisions about the others.
    pub(crate) hidden: Vec<Content>,
    /// Calls that run after the host gave its results.
    pub(crate) deferred: Vec<Content>,
    /// All calls of the batch.
    pub(crate) order: Vec<CallRef>,
}

impl Held {
    pub(super) fn is_empty(&self) -> bool {
        self.hidden.is_empty() && self.deferred.is_empty() && self.order.is_empty()
    }
}

impl Run {
    /// Before the caller gets an answer that waits for somebody. The new requests take the place of the old ones, because an
    /// answer to an old batch must not run anything any more.
    ///
    /// # Errors
    ///
    /// Two requests have the same id. Then the session does not change.
    pub(crate) fn store_requests(&self, response: &ChatResponse, held: &Held) -> Result<()> {
        let contents = response
            .messages
            .iter()
            .flat_map(|message| &message.contents);
        let waiting: Vec<&Content> = contents
            .filter(|content| content.user_input_request)
            .collect();
        let is_request = |content: &&&Content| content.as_approval_request().is_some();
        let requests: Vec<Content> = waiting
            .iter()
            .filter(is_request)
            .map(|content| content.detached())
            .collect();
        let Some(session) = self.approval_session().cloned() else {
            return Ok(());
        };
        if requests.is_empty() && held.deferred.is_empty() {
            return Ok(());
        }
        check_ids(&requests)?;
        session.update(keys::APPROVALS, |record: &mut Approvals| {
            if !requests.is_empty() {
                store_group(record, &requests, held);
            }
            record.pause = pause_of(&waiting, held);
        })
    }

    /// Some calls of a batch have a result, and others wait. The service cannot get the results yet, so they wait in the session with
    /// the calls that wait for the host, and with the input that no model call has carried.
    pub(crate) fn store_finished(
        &self,
        contents: &[Content],
        held: &Held,
        input: Option<&[Message]>,
    ) -> Result<()> {
        let Some(session) = self.approval_session() else {
            return Ok(());
        };
        if !contents.iter().any(is_result) {
            self.forget_open_batch();
            return Ok(());
        }
        // A tool can ask several things at once. Its call has one answer all the same.
        let mut asked = HashSet::new();
        let is_first = |item: &Item| {
            let call = item.request.as_ref();
            let call = call.map(|content| CallRef::of(call_in(content).unwrap_or(content)));
            call.is_none_or(|call| call.call_id.is_none() || asked.insert(call))
        };
        let items: Vec<Item> = contents
            .iter()
            .filter_map(|content| match &content.kind {
                _ if is_result(content) => Some(Item::finished(content)),
                ContentKind::ApprovalRequest(_) => Some(Item::waiting(ItemKind::Approval, content)),
                _ => is_for_host(content).then(|| Item::waiting(ItemKind::Host, content)),
            })
            .filter(is_first)
            .collect();
        // Beside a call of the service computer alone, the caller brings the results again: it has all of them.
        let is_ours = |item: &Item| {
            let request = item.request.as_ref();
            item.is_open()
                && request.is_some_and(|call| !matches!(call.kind, ContentKind::ComputerCall(_)))
        };
        if !items.iter().any(is_ours) {
            return Ok(());
        }
        // The items have the results and the requests already.
        let is_new = |content: &Content| !contents.iter().any(|known| is_copy(known, content));
        let messages = input.unwrap_or_default().iter();
        let messages = messages.filter_map(|message| for_later(message, is_new));
        let messages = messages.collect();
        session.update(keys::APPROVALS, |record: &mut Approvals| {
            record.pause = Some(Pause {
                items,
                deferred_function_calls: held.deferred.iter().map(Content::detached).collect(),
                function_call_order: held.order.clone(),
                messages,
                ..Pause::default()
            });
        })?;
        // The results are here now. A second copy would give the service two results for one call.
        self.forget_open_batch();
        Ok(())
    }
}

/// An input without all answers. With a conversation of the service, no history has the other messages of this input, so they wait
/// with the batch. A caller that tries again brings them again: each message that waits takes the place of one equal message.
pub(super) fn keep_input(record: &mut Approvals, entries: &[Entry], used: &HashSet<Place>) {
    let messages = if let Some(pause) = &mut record.pause {
        &mut pause.messages
    } else {
        let mut groups = record.groups.iter_mut();
        let Some(group) = groups.find(|group| !group.approval_responses.is_empty()) else {
            return;
        };
        &mut group.messages
    };
    let mut known: Counted = messages.iter().map(json_of).collect();
    for (number, entry) in entries.iter().enumerate() {
        if entry.origin != Origin::Input {
            continue;
        }
        let mut places = (0..).map(|part| (number, part));
        let is_rest = |_: &Content| places.next().is_none_or(|place| !used.contains(&place));
        let rest = for_later(&entry.message, is_rest);
        messages.extend(rest.filter(|rest| !known.take(&json_of(rest))));
    }
}

/// Two equal messages have the same text. So a long list needs only one look at each message.
pub(super) fn json_of(message: &Message) -> String {
    serde_json::to_string(message).unwrap_or_else(|_| format!("{message:?}"))
}

/// The parts of a message that the model still must see. Requests, decisions and consents are nothing for it.
fn for_later(message: &Message, mut is_new: impl FnMut(&Content) -> bool) -> Option<Message> {
    let mut later = message.clone();
    later.contents.retain(|content| {
        let is_about_calls = content.as_approval_request().is_some()
            || content.as_approval_response().is_some()
            || is_consent(content);
        is_new(content) && !is_about_calls
    });
    for content in &mut later.contents {
        *content = content.detached();
    }
    (!later.contents.is_empty()).then_some(later)
}

/// Requests that came up while approved calls ran. The ones that still wait stay.
pub(super) fn store_more_requests(session: &Session, requests: &[Content]) -> Result<()> {
    if requests.is_empty() {
        return Ok(());
    }
    session.update(keys::APPROVALS, |record: &mut Approvals| {
        let mut all = record.pending.clone();
        all.extend(requests.iter().map(Content::detached));
        check_ids(&all)?;
        record.pending = all;
        Ok(())
    })?
}

fn is_consent(content: &Content) -> bool {
    matches!(content.kind, ContentKind::ConsentRequest(_))
}

/// True for a part that the host must answer with a result.
fn is_for_host(content: &Content) -> bool {
    content.user_input_request && !is_consent(content) && content.as_approval_request().is_none()
}

fn check_ids(requests: &[Content]) -> Result<()> {
    let mut seen = HashSet::new();
    match requests.iter().map(request_id).find(|id| !seen.insert(*id)) {
        Some(id) => {
            let text = format!("Duplicate approval request id '{id}' in the active batch.");
            Err(Error::new(ErrorKind::InvalidValue, text))
        }
        None => Ok(()),
    }
}

fn store_group(record: &mut Approvals, requests: &[Content], held: &Held) {
    record.pending = requests.to_vec();
    let ids: HashSet<&str> = requests.iter().map(request_id).collect();
    record.groups.retain(|group| {
        let mut visible = group.approval_request_ids.iter();
        visible.all(|id| ids.contains(id.as_str()))
    });
    let local = requests
        .iter()
        .filter(|request| !is_hosted_approval(request));
    let local: Vec<String> = local
        .map(|request| request_id(request).to_owned())
        .collect();
    if !held.order.is_empty() && !local.is_empty() {
        let hidden = held.hidden.iter().map(Content::detached).collect();
        let group = Group::new(local, hidden, held.order.clone());
        record
            .groups
            .retain(|known| known.approval_request_ids != group.approval_request_ids);
        record.groups.push(group);
    }
}

/// The batch must wait as one when a person and the host must answer, or when calls wait for the host.
fn pause_of(waiting: &[&Content], held: &Held) -> Option<Pause> {
    let items: Vec<Item> = waiting
        .iter()
        .filter_map(|content| {
            if is_for_host(content) {
                Some(Item::waiting(ItemKind::Host, content))
            } else {
                let is_local =
                    content.as_approval_request().is_some() && !is_hosted_approval(content);
                is_local.then(|| Item::waiting(ItemKind::Approval, content))
            }
        })
        .collect();
    let has = |kind| items.iter().any(|item: &Item| item.kind == kind);
    let has_calls = !held.deferred.is_empty();
    if !has(ItemKind::Host) || !(has(ItemKind::Approval) || has_calls) {
        return None;
    }
    Some(Pause {
        items,
        deferred_function_calls: held.deferred.iter().map(Content::detached).collect(),
        function_call_order: if has_calls {
            held.order.clone()
        } else {
            Vec::new()
        },
        ..Pause::default()
    })
}
