//! What a session holds while a call waits. The names in JSON are the ones of the Python version, and both can read them.
//!
//! This record is the only authority. An answer of a caller is a claim about it.

use agent_framework_core::types::{Content, ContentKind, JsonMap, Message, Result};
use agent_framework_core::{Session, keys};
use serde::{Deserialize, Serialize};

use crate::contents::{id_of, is_hosted_call, question_ids};

/// The value of the key [`keys::APPROVALS`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Approvals {
    /// The requests that wait for a decision, in the order of the model.
    #[serde(
        rename = "pending_approval_requests",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) pending: Vec<Content>,
    /// The batches of these requests.
    #[serde(
        rename = "already_approved_approval_request_groups",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(crate) groups: Vec<Group>,
    /// The batch that waits for the host.
    #[serde(
        rename = "pending_mixed_pause_batch",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) pause: Option<Pause>,
    /// Values of the middleware for standing approvals, and values that this version does not know.
    #[serde(flatten)]
    pub(crate) other: JsonMap,
}

/// The requests of one answer of the model. Nothing of it runs before each request has a decision.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Group {
    /// The requests that the caller got.
    #[serde(default)]
    pub(crate) approval_request_ids: Vec<String>,
    /// The calls that need no approval and wait for the others. The caller got no request for them.
    #[serde(default)]
    pub(crate) approval_requests: Vec<Content>,
    /// All calls of the answer.
    #[serde(default)]
    pub(crate) function_call_order: Vec<CallRef>,
    /// The decisions that are here while others are missing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) approval_responses: Vec<Content>,
    /// The other parts of an input that had not all decisions. The Python version does not know this field.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) messages: Vec<Message>,
    #[serde(flatten)]
    pub(crate) other: JsonMap,
}

/// The two ids of a call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct CallRef {
    #[serde(default)]
    pub(crate) id: Option<String>,
    #[serde(default)]
    pub(crate) call_id: Option<String>,
}

/// A batch that waits for results of the host, and for something else.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Pause {
    #[serde(default)]
    pub(crate) items: Vec<Item>,
    /// The calls that could run and wait for the host.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) deferred_function_calls: Vec<Content>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) function_call_order: Vec<CallRef>,
    /// The input that no model call has carried yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) messages: Vec<Message>,
    /// The counters of the run.
    #[serde(
        rename = "deferred_budget_state",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) budget: Option<JsonMap>,
    #[serde(flatten)]
    pub(crate) other: JsonMap,
}

/// One part of a [`Pause`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Item {
    pub(crate) kind: ItemKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) request: Option<Content>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) response: Option<Content>,
}

/// Who answers an [`Item`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ItemKind {
    /// A person.
    Approval,
    /// The host.
    Host,
    /// Nobody: the call has its result.
    Result,
}

impl Approvals {
    /// True when nothing waits for an answer.
    pub(crate) fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.groups.is_empty() && self.pause.is_none()
    }
}

impl Item {
    /// A part that waits for its answer.
    pub(crate) fn waiting(kind: ItemKind, request: &Content) -> Self {
        Self {
            kind,
            request: Some(request.detached()),
            response: None,
        }
    }

    /// A call that has its result.
    pub(crate) fn finished(result: &Content) -> Self {
        Self {
            kind: ItemKind::Result,
            request: None,
            response: Some(result.detached()),
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.kind != ItemKind::Result && self.response.is_none()
    }
}

impl Group {
    pub(crate) fn new(ids: Vec<String>, hidden: Vec<Content>, order: Vec<CallRef>) -> Self {
        Self {
            approval_request_ids: ids,
            approval_requests: hidden,
            function_call_order: order,
            ..Self::default()
        }
    }
}

impl CallRef {
    pub(crate) fn of(content: &Content) -> Self {
        let (id, call_id) = match &content.kind {
            ContentKind::ComputerCall(call) => (Some(call.id.as_str()), Some(&call.call_id)),
            ContentKind::FunctionCall(call) => (call.id.as_deref(), Some(&call.call_id)),
            ContentKind::FunctionResult(result) => (result.id.as_deref(), Some(&result.call_id)),
            ContentKind::ComputerResult(result) => (result.id.as_deref(), Some(&result.call_id)),
            _ => {
                let ids = question_ids(content);
                let (call_id, id) = ids.map_or((None, None), |(call_id, id)| (Some(call_id), id));
                return Self { id, call_id };
            }
        };
        Self {
            id: id.map(str::to_owned),
            call_id: call_id.cloned(),
        }
    }
}

/// Looks at the record. A missing record is an empty one, and a look never makes one.
///
/// # Errors
///
/// The record is damaged. It is never read as "nothing waits".
pub(crate) fn look<O>(session: &Session, look: impl FnOnce(&Approvals) -> O) -> Result<O> {
    session.read(keys::APPROVALS, |state: Option<&Approvals>| match state {
        Some(state) => look(state),
        None => look(&Approvals::default()),
    })
}

/// The id of an approval request.
pub(crate) fn request_id(request: &Content) -> &str {
    request
        .as_approval_request()
        .map_or("", |request| request.id.as_str())
}

/// The call in an approval request or in an approval response.
pub(crate) fn call_in(content: &Content) -> Option<&Content> {
    if let Some(request) = content.as_approval_request() {
        return Some(&request.function_call);
    }
    content.as_approval_response()?.function_call.as_deref()
}

/// The id that an answer to this request has: the framework id of a local call, and the id of the provider for its own tool.
pub(crate) fn occurrence_id(request: &Content) -> Option<&str> {
    let call = call_in(request)?;
    if is_hosted_call(call) {
        return None;
    }
    id_of(call)
}
