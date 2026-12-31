//! Reads a whole answer.

use std::fmt;

use agent_framework_core::types::{ChatResponse, Message, Raw, Result, Role};
use agent_framework_core::{confirm_end, is_local_call};
use agent_framework_transport::utc;
use bytes::Bytes;
use http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::Value;

use super::choice::{contents, finish_reason, properties};
use super::{CompletionDialect, usage};
use crate::response::AnswerFacts;
use crate::response::errors::{error_of, failed, unreadable};
use crate::response::json::{Fields, RawJson};
use crate::response::repair::or_absent;

/// The fields of an answer, whole or in pieces. A field of an odd type counts as absent.
#[derive(Deserialize)]
pub(super) struct Body {
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) id: Option<String>,
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) model: Option<String>,
    #[serde(default, deserialize_with = "or_absent")]
    created: Option<f64>,
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) choices: Option<Vec<Value>>,
    pub(super) usage: Option<Value>,
    #[serde(default, deserialize_with = "or_absent")]
    pub(super) system_fingerprint: Option<String>,
    pub(super) error: Option<Value>,
}

impl Body {
    /// When the answer began. Azure sends 0 in a piece that does not know it.
    pub(super) fn created_at(&self) -> Option<String> {
        utc(self.created.filter(|seconds| *seconds > 0.0)?)
    }

    pub(super) fn id(&self) -> Option<&str> {
        self.id.as_deref().filter(|id| !id.is_empty())
    }

    pub(super) fn model(&self) -> Option<&str> {
        self.model.as_deref().filter(|model| !model.is_empty())
    }
}

/// `model` is the one of the request. It counts when the service names none.
pub(super) fn read(
    body: Bytes,
    headers: HeaderMap,
    model: Option<String>,
    dialect: &dyn CompletionDialect,
) -> Result<ChatResponse> {
    let read = |json: &RawJson| Ok((json.parse::<Body>()?, json.clone()));
    let (body, json) = RawJson(body).tolerant(read)?;
    let Some(choices) = &body.choices else {
        // A gateway can send an error with a status of success.
        return Err(match body.error.filter(|error| !error.is_null()) {
            Some(error) => {
                let mut cause = error_of(&error);
                cause.status = Some(StatusCode::OK);
                cause.headers = headers;
                failed(cause)
            }
            None => unreadable(NotAnAnswer),
        });
    };
    let mut response = ChatResponse {
        response_id: body.id().map(str::to_owned),
        created_at: body.created_at(),
        model: body.model().map(str::to_owned).or(model),
        usage_details: body.usage.as_ref().and_then(usage::read),
        raw: Raw::new(json),
        ..ChatResponse::default()
    };
    response.raw.append(Raw::new(AnswerFacts::with(headers)));
    let mut logprobs = None;
    for choice in choices {
        let contents = match choice.field("message") {
            Some(message) => contents(message, None, dialect)?,
            None => Vec::new(),
        };
        let reason = finish_reason(choice);
        // Each choice has its own end.
        if contents.iter().any(is_local_call) {
            confirm_end(reason.as_ref(), true)?;
        }
        let mut message = Message::new(Role::ASSISTANT, contents);
        // Several choices are several answers, and the service has no id for each of them.
        message.message_id = response.response_id.clone().filter(|_| choices.len() == 1);
        response.messages.push(message);
        response.finish_reason = reason.or(response.finish_reason);
        logprobs = choice.field("logprobs");
    }
    let fingerprint = body.system_fingerprint.as_deref();
    response.additional_properties = properties(fingerprint, logprobs);
    Ok(response)
}

#[derive(Debug)]
struct NotAnAnswer;

impl fmt::Display for NotAnAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the body has no choices")
    }
}

impl std::error::Error for NotAnAnswer {}
