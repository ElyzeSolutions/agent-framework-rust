//! What the agent asks from the caller.

use std::borrow::Cow;

use agent_framework_core::Session;
use agent_framework_core::types::{AgentResponse, Content, ContentKind, Error, ErrorKind};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::{issue_approvals, prune_approvals, unanswered_approvals};
use serde_json::{Value, json};

use crate::failure::Failure;

/// The requests of one turn in the order of the agent: approvals, consents, and calls of tools that the caller runs.
#[derive(Default)]
pub(crate) struct Requests(Vec<Content>);

/// The id of a call. Only some types have a field for it, and others carry it in their JSON form.
fn call_id(content: &Content) -> Option<String> {
    match &content.kind {
        ContentKind::FunctionCall(call) => Some(call.call_id.clone()),
        ContentKind::FunctionResult(result) => Some(result.call_id.clone()),
        _ => Some(content.to_json().get("call_id")?.as_str()?.to_owned()),
    }
}

fn is_result(content: &Content) -> bool {
    content.type_name().ends_with("_result")
}

/// The id of the call that a part answers.
pub(crate) fn answered_call(content: &Content) -> Option<String> {
    is_result(content).then(|| call_id(content)).flatten()
}

impl Requests {
    pub(crate) fn add(&mut self, contents: &[Content]) {
        for content in contents {
            if let Some(id) = answered_call(content) {
                // The agent ran this call itself after all, so the caller must not run it.
                self.0.retain(|request| {
                    let is_question = matches!(
                        request.kind,
                        ContentKind::ApprovalRequest(_) | ContentKind::ConsentRequest(_)
                    );
                    is_question || call_id(request).as_deref() != Some(&id)
                });
            } else if content.user_input_request && !self.has_consent(content) {
                self.0.push(content.clone());
            }
        }
    }

    pub(crate) fn add_answer(&mut self, answer: &AgentResponse) {
        for message in &answer.messages {
            self.add(&message.contents);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn has_consent(&self, content: &Content) -> bool {
        let link = |content: &Content| match &content.kind {
            ContentKind::ConsentRequest(request) => Some(request.consent_link.clone()),
            _ => None,
        };
        let new = link(content);
        new.is_some() && self.0.iter().any(|request| link(request) == new)
    }

    /// The frames for the caller. Each approval gets a new id, which the session knows. So save the session before the frames go out.
    ///
    /// # Errors
    ///
    /// A request cannot go to the caller. Then the session must not be saved: it would wait for an answer that nobody can give.
    pub(crate) fn into_frames(
        self,
        session: &Session,
        origins: &ConsentOrigins,
        takes_results: bool,
    ) -> Result<Vec<Value>, Failure> {
        let is_approval = |request: &&Content| request.as_approval_request().is_some();
        let approvals: Vec<Content> = self.0.iter().filter(is_approval).cloned().collect();
        // The texts for a wrong question are fixed. An error of a damaged session can have a part of it.
        let damaged = |error: Error| match error.kind() {
            ErrorKind::AgentInvalidResponse => Failure::output(error.message().to_owned()),
            _ => Failure::invocation(),
        };
        prune_approvals(session).map_err(damaged)?;
        let mut frames = Vec::new();
        let mut issued = Vec::new().into_iter();
        if approvals.is_empty() {
            // For example after an answer to one part of a batch. The caller gets the ids again that it has.
            let open = unanswered_approvals(session).map_err(damaged)?;
            frames.extend(open.iter().map(approval));
        } else {
            issued = issue_approvals(session, &approvals)
                .map_err(damaged)?
                .into_iter();
        }
        for request in &self.0 {
            frames.push(match &request.kind {
                ContentKind::ApprovalRequest(_) => {
                    let text = "An approval request needs a stored agent session.";
                    approval(&issued.next().ok_or_else(|| Failure::output(text))?)
                }
                ContentKind::ConsentRequest(_) => consent(request, origins)?,
                _ if takes_results => {
                    json!({"type": "request_info", "request_id": call_id(request), "data": request})
                }
                _ => {
                    return Err(Failure::output(
                        "The agent asked the caller to run a tool, but this host accepts a tool result from the caller only with \
                         parse_input. Supply parse_input to InvocationsHost to host tools that the caller runs.",
                    ));
                }
            });
        }
        Ok(frames)
    }
}

fn approval(request: &Content) -> Value {
    let id = request.as_approval_request().map(|request| &request.id);
    let mut shown = request.clone();
    // A value that the program sets is not the one of the model, and the person must see this. The session keeps the recorded call.
    let call = request.shown_call().map(Cow::into_owned);
    if let (Some(call), Some(body)) = (call, shown.as_approval_request_mut()) {
        *body.function_call = call;
    }
    json!({"type": "request_info", "request_id": id, "data": shown})
}

/// A consent has no id, because nobody answers it: the person gives it on a page, and the caller then sends a new turn.
fn consent(request: &Content, origins: &ConsentOrigins) -> Result<Value, Failure> {
    match &request.kind {
        ContentKind::ConsentRequest(consent) if origins.allows(&consent.consent_link) => {
            Ok(json!({"type": "request_info", "data": request}))
        }
        _ => Err(Failure::output(
            "OAuth consent request content must include an allowed safe HTTPS consent link.",
        )),
    }
}

/// The frames for consents that an error asked for.
pub(crate) fn consents(
    contents: &[Content],
    origins: &ConsentOrigins,
) -> Result<Vec<Value>, Failure> {
    let mut requests = Requests::default();
    requests.add(contents);
    requests.0.iter().map(|it| consent(it, origins)).collect()
}
