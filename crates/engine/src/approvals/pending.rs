//! What a host may read about a session, to tell its client what waits. Nothing here changes the session.

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::Session;
use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind, Result};
use serde_json::Value;

use super::bind::{REQUEST_ID, bind};
use super::state::{ItemKind, look, request_id};

/// The requests that wait for a decision, by their id.
///
/// # Errors
///
/// The record of the session is damaged, or two requests have the same id.
pub fn pending_approvals(session: &Session) -> Result<BTreeMap<String, Content>> {
    let pending = look(session, |record| record.pending.clone())?;
    let mut by_id = BTreeMap::new();
    for request in pending {
        let id = request_id(&request).to_owned();
        if by_id.contains_key(&id) {
            let text = format!("Duplicate pending approval request id '{id}'.");
            return Err(Error::new(ErrorKind::Storage, text));
        }
        by_id.insert(id, request);
    }
    Ok(by_id)
}

/// The answer of a caller, made again from the record: only the yes or no and the notes come from the caller, and the call is the one
/// that the person saw. It has the id of its request. `None`: the session has no such request, or the answer names another call. The request still waits.
///
/// # Errors
///
/// The record of the session is damaged.
pub fn bind_approval(session: &Session, answer: &Content) -> Result<Option<Content>> {
    let bound = look(session, |record| bind(&record.pending, answer))?;
    Ok(bound.map(|bound| {
        let mut answer = bound.response;
        // The run binds it again, and only this id finds each kind of request.
        if let Some(body) = answer.as_approval_response_mut() {
            body.id = bound.request_id;
        }
        answer.additional_properties.remove(REQUEST_ID);
        answer
    }))
}

/// The ids of the requests that still need a decision. A decision that waits for the rest of its batch counts.
///
/// # Errors
///
/// The record of the session is damaged.
pub fn pending_approval_ids(session: &Session) -> Result<BTreeSet<String>> {
    look(session, |record| {
        let mut ids: BTreeSet<String> = record
            .pending
            .iter()
            .map(request_id)
            .map(str::to_owned)
            .collect();
        let responses = record
            .groups
            .iter()
            .flat_map(|group| &group.approval_responses);
        for id in responses.filter_map(answered_id) {
            ids.remove(id);
        }
        let items = record.pause.iter().flat_map(|pause| &pause.items);
        for item in items.filter(|item| item.kind == ItemKind::Approval) {
            let Some(id) = item.request.as_ref().map(request_id) else {
                continue;
            };
            if item.response.is_some() {
                ids.remove(id);
            } else {
                ids.insert(id.to_owned());
            }
        }
        ids
    })
}

/// The calls of a mixed pause that the host answers: the type and the `call_id`, and whether the call is still open.
///
/// # Errors
///
/// The record of the session is damaged.
pub fn waiting_host_calls(session: &Session) -> Result<BTreeMap<(String, String), bool>> {
    look(session, |record| {
        let items = record.pause.iter().flat_map(|pause| &pause.items);
        let hosts = items.filter(|item| item.kind == ItemKind::Host);
        let mut calls = BTreeMap::new();
        for item in hosts {
            let Some(request) = &item.request else {
                continue;
            };
            let call_id = match &request.kind {
                ContentKind::FunctionCall(call) => &call.call_id,
                ContentKind::ComputerCall(call) => &call.call_id,
                _ => continue,
            };
            let key = (request.type_name().to_owned(), call_id.clone());
            let is_open = calls.entry(key).or_insert(false);
            *is_open |= item.response.is_none();
        }
        calls
    })
}

/// The ids of the requests that a `ToolApproval` holds back. It shows them one after the other.
///
/// # Errors
///
/// A value of the session has no JSON form.
pub fn queued_approval_ids(session: &Session) -> Result<BTreeSet<String>> {
    ids_in_all_values(session, "queued_approval_requests", |content| {
        content.get("id")?.as_str()
    })
}

/// The ids of the requests whose decisions a `ToolApproval` has and did not use yet.
///
/// # Errors
///
/// A value of the session has no JSON form.
pub fn collected_approval_ids(session: &Session) -> Result<BTreeSet<String>> {
    ids_in_all_values(session, "collected_approval_responses", |content| {
        // An answer from `bind_approval` has the id of its request as its own id. One of the Python version names it beside.
        let properties = content.get("additional_properties");
        let named = properties.and_then(|properties| properties.get(REQUEST_ID));
        named.or_else(|| content.get("id"))?.as_str()
    })
}

fn answered_id(response: &Content) -> Option<&str> {
    response.additional_properties.get(REQUEST_ID)?.as_str()
}

/// The middleware can have another key in the session, so this looks at all values.
fn ids_in_all_values(
    session: &Session,
    name: &str,
    id: impl Fn(&Value) -> Option<&str>,
) -> Result<BTreeSet<String>> {
    let state = session.state()?;
    let lists = state
        .values()
        .filter_map(|value| value.get(name)?.as_array());
    let ids = lists.flatten().filter_map(id);
    Ok(ids.map(str::to_owned).collect())
}
