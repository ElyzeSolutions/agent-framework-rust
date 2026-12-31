//! What a person decides, and the requests that wait for it.

use std::fmt;

use agent_framework_core::types::{Arguments, Content, ContentKind, Message, Result, Role};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::invalid;

/// The event with a [`Decision`].
pub const DECISION: &str = "decision";
/// The event that ends a run. Its content does not matter.
pub const CANCEL: &str = "cancel";

/// The answer of a person to one open request of a durable agent.
///
/// The scheduler does not know who sent it. Your program checks the right of the person before it sends a decision.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    /// The id of this decision, for the records of your program.
    pub decision_id: String,
    /// The request, see [`OpenRequest::request_id`].
    pub request_id: String,
    /// For an approval: whether the tool may run. All but `true` is a no.
    #[serde(default)]
    pub approved: bool,
    /// For a question: the answer. In JSON a `null` is an answer, and a field that is not there is none.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub answer: Option<Value>,
    /// Why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The arguments that the person saw. When the call has others, the decision does not count. A `null` says that the person saw none.
    /// Without this field nobody compares them.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub arguments: Option<Value>,
    /// Who decided.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
}

/// A field that is there. `Option` alone reads a `null` as a field that is not there, and the answer of the person is lost.
fn present<'de, D: Deserializer<'de>>(field: D) -> std::result::Result<Option<Value>, D::Error> {
    Value::deserialize(field).map(Some)
}

impl Decision {
    /// Allows or refuses a tool call. The decision gets a random id.
    pub fn approval(request_id: impl Into<String>, approved: bool) -> Self {
        Self {
            decision_id: uuid::Uuid::new_v4().simple().to_string(),
            request_id: request_id.into(),
            approved,
            answer: None,
            reason: None,
            arguments: None,
            decided_by: None,
        }
    }

    /// Answers a question.
    pub fn answer(request_id: impl Into<String>, answer: impl Into<Value>) -> Self {
        Self {
            answer: Some(answer.into()),
            ..Self::approval(request_id, false)
        }
    }
}

/// Only the ids and the decision. The reason, the answer and the person are private.
impl fmt::Debug for Decision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decision")
            .field("decision_id", &self.decision_id)
            .field("request_id", &self.request_id)
            .field("approved", &self.approved)
            .finish_non_exhaustive()
    }
}

/// A request that waits for a person, as the status of the orchestration shows it. It has no argument and no text: the
/// dashboard of the scheduler shows the status, too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct OpenRequest {
    /// The id for the [`Decision`]. It holds for this one answer: a decision that comes twice cannot count for a later request, also
    /// when the model gives both requests the same id.
    pub request_id: String,
    /// The id of the request in the answer of the agent. With the turn and the session of [`RunStatus`](super::RunStatus) a program can
    /// read the answer and show the arguments to the person, see [`RemoteAgent::handle`](crate::RemoteAgent::handle).
    pub content_id: String,
    /// The name of the tool.
    pub tool: String,
    /// The type of the request, for example `function_approval_request`, or `function_call` for a question.
    pub kind: String,
}

/// The open requests of one answer, with the decisions that came for them.
pub(super) struct Waiting(Vec<(OpenRequest, Content, Option<Content>)>);

/// Why a decision does not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dropped {
    /// The event is no decision.
    Unreadable,
    /// No open request has the id.
    Unknown,
    /// Another decision came before it.
    Late,
    /// The person saw other arguments.
    OtherArguments,
    /// The decision has no answer to a question.
    NoAnswer,
}

impl Waiting {
    /// The requests of an answer, in their order. A request without an id cannot get a decision.
    pub(super) fn new<'a>(
        turn: &str,
        requests: impl IntoIterator<Item = &'a Content>,
    ) -> Result<Self> {
        let mut found: Vec<(OpenRequest, Content, Option<Content>)> = Vec::new();
        for content in requests {
            let open = describe(turn, content).ok_or_else(|| {
                invalid("A request for a person has no id, so nobody can answer it.")
            })?;
            if !found
                .iter()
                .any(|(old, ..)| old.request_id == open.request_id)
            {
                found.push((open, content.clone(), None));
            }
        }
        Ok(Self(found))
    }

    /// The requests without a decision.
    pub(super) fn open(&self) -> impl Iterator<Item = &OpenRequest> {
        let open = self.0.iter().filter(|(.., answer)| answer.is_none());
        open.map(|(request, ..)| request)
    }

    /// Takes the content of an event.
    pub(super) fn decide(&mut self, event: Value) -> std::result::Result<(), Dropped> {
        let decision = Decision::deserialize(event).map_err(|_| Dropped::Unreadable)?;
        let place = self.0.iter_mut();
        let mut place = place.filter(|(open, ..)| open.request_id == decision.request_id);
        let (_, request, answer) = place.next().ok_or(Dropped::Unknown)?;
        if answer.is_some() {
            return Err(Dropped::Late);
        }
        if let Some(seen) = &decision.arguments
            && !is_same(seen, call_of(request).arguments())
        {
            return Err(Dropped::OtherArguments);
        }
        *answer = Some(reply(request, &decision).ok_or(Dropped::NoAnswer)?);
        Ok(())
    }

    /// Refuses all that is open.
    pub(super) fn refuse(&mut self, reason: &str) {
        for (open, request, answer) in &mut self.0 {
            if answer.is_none() {
                let decision = Decision {
                    decision_id: String::new(),
                    reason: Some(reason.to_owned()),
                    ..Decision::answer(open.request_id.as_str(), json!(reason))
                };
                *answer = reply(request, &decision);
            }
        }
    }

    /// The answers for the agent, in the order of the requests.
    pub(super) fn into_message(self) -> Message {
        let answers = self.0.into_iter().filter_map(|(.., answer)| answer);
        Message::new(Role::USER, answers.collect())
    }
}

/// The call that a request is about.
fn call_of(request: &Content) -> &Content {
    match &request.kind {
        ContentKind::ApprovalRequest(approval) => &approval.function_call,
        _ => request,
    }
}

fn describe(turn: &str, request: &Content) -> Option<OpenRequest> {
    let id = match &request.kind {
        ContentKind::ApprovalRequest(approval) => Some(approval.id.as_str()),
        ContentKind::FunctionCall(call) => call.id.as_deref().or(Some(call.call_id.as_str())),
        // Many services give no id. One answer has at most one page for a consent.
        ContentKind::ConsentRequest(consent) => consent.id.as_deref().or(Some("consent")),
        _ => None,
    };
    let call = call_of(request);
    let tool = match &call.kind {
        ContentKind::FunctionCall(call) => call.name.clone(),
        _ => call.type_name().to_owned(),
    };
    let id = id.filter(|id| !id.is_empty())?;
    Some(OpenRequest {
        request_id: format!("{turn}/{id}"),
        content_id: id.to_owned(),
        tool,
        kind: request.type_name().to_owned(),
    })
}

/// The content for the agent.
fn reply(request: &Content, decision: &Decision) -> Option<Content> {
    match &request.kind {
        ContentKind::ApprovalRequest(_) => {
            let mut answer = request.to_approval_response(decision.approved).ok()?;
            if let Some(reason) = &decision.reason {
                answer = answer.with_property("reason", reason.as_str());
            }
            Some(answer)
        }
        ContentKind::FunctionCall(call) => {
            let text = match decision.answer.as_ref()? {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            Some(Content::function_result(call.call_id.as_str(), text))
        }
        // A person gave a consent on the page of the service. The agent only has to go on.
        _ => Some(Content::text("Continue.")),
    }
}

/// No arguments and an empty object are the same.
fn is_same(seen: &Value, arguments: Option<&Arguments>) -> bool {
    let arguments = arguments.map_or_default(Arguments::to_map);
    match seen {
        Value::Null => arguments.is_empty(),
        Value::Object(seen) => *seen == arguments,
        _ => false,
    }
}
