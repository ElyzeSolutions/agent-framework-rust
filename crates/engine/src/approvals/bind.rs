//! Compares an answer of a caller with the requests in the session.
//!
//! The answer says only two things: which request it means, and yes or no. The call always comes from the record.

use agent_framework_core::types::{ApprovalResponse, Content};
use serde_json::Value;

use super::state::{call_in, occurrence_id, request_id};
use crate::contents::{id_of, is_hosted_approval};

/// On an answer that is bound: the id of its request.
pub(crate) const REQUEST_ID: &str = "_approval_request_id";
/// On a request for changed arguments.
pub(crate) const REPLACEMENT: &str = "_replacement_approval_request";
/// The Python version puts it on an answer that no person gave.
const EXEMPTION: &str = "_approval_exemption_only";

/// An answer that belongs to a request of this session.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Bound {
    /// The id of the request.
    pub(crate) request_id: String,
    /// The answer, made again from the record.
    pub(crate) response: Content,
}

impl Bound {
    /// The call of the record.
    pub(crate) fn call(&self) -> Option<&Content> {
        call_in(&self.response)
    }

    pub(crate) fn is_yes(&self) -> bool {
        is_yes(&self.response)
    }

    /// Reads an answer that waits in the session.
    pub(crate) fn from_saved(response: &Content) -> Option<Self> {
        let id = response.additional_properties.get(REQUEST_ID)?;
        Some(Self {
            request_id: id.as_str()?.to_owned(),
            response: response.clone(),
        })
    }
}

/// True only for a clear yes.
pub(crate) fn is_yes(response: &Content) -> bool {
    let response = response.as_approval_response();
    response.is_some_and(|response| response.approved)
}

/// Finds the request that an answer means. `None`: the session has no such request, or the answer names another call.
///
/// The `call_id` alone names nothing, because a provider can use it again.
pub(crate) fn bind(pending: &[Content], answer: &Content) -> Option<Bound> {
    let body = answer.as_approval_response()?;
    let request = find(pending, body)?;
    let call = call_in(request)?;
    let own_id = occurrence_id(request);
    if !has_right_identity(request, own_id, body) {
        return None;
    }
    let id = own_id.unwrap_or(&body.id);
    let mut response = Content::approval_response(id, body.approved, Some(call.detached()));
    response.annotations.clone_from(&answer.annotations);
    response
        .additional_properties
        .clone_from(&answer.additional_properties);
    // Anybody can write these names. Only the record says what they say.
    response.additional_properties.remove(REPLACEMENT);
    response.additional_properties.remove(EXEMPTION);
    let request_id = request_id(request).to_owned();
    let link = Value::from(request_id.as_str());
    response
        .additional_properties
        .insert(REQUEST_ID.to_owned(), link);
    Some(Bound {
        request_id,
        response,
    })
}

/// By the id of the request, or else by the framework id of its call when exactly one request has it.
fn find<'a>(pending: &'a [Content], body: &ApprovalResponse) -> Option<&'a Content> {
    let mut requests = pending.iter();
    if let Some(request) = requests.find(|request| request_id(request) == body.id) {
        return Some(request);
    }
    let mut same = pending.iter().filter(|request| {
        !is_replacement(request) && occurrence_id(request) == Some(body.id.as_str())
    });
    let request = same.next()?;
    same.next().is_none().then_some(request)
}

fn has_right_identity(request: &Content, own_id: Option<&str>, body: &ApprovalResponse) -> bool {
    let Some(own_id) = own_id else {
        if !is_hosted_approval(request) {
            tracing::warn!(
                "an approval of an old session is used: its call has no framework id; finish such approvals soon"
            );
        }
        // The id of the request is the only one there is, and `find` compared it.
        return true;
    };
    let embedded = body.function_call.as_deref();
    let has_same_call = embedded.is_some_and(|call| id_of(call) == Some(own_id));
    if body.id == own_id || is_replacement(request) {
        return embedded.is_none() || has_same_call;
    }
    if has_same_call {
        tracing::warn!(
            "an approval response used the id of an old request; use the framework id of the call"
        );
    }
    has_same_call
}

pub(crate) fn is_replacement(request: &Content) -> bool {
    request.additional_properties.get(REPLACEMENT) == Some(&Value::Bool(true))
}
