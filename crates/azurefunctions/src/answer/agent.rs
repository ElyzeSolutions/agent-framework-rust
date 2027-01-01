//! The answer to a request to an agent.

use agent_framework_core::types::JsonMap;
use agent_framework_durable::RunAnswer;
use http::{HeaderValue, StatusCode};
use serde_json::{Value, json};

use super::{End, HttpReply, old_names};
use crate::{AnswerFormat, RequestError};

const SESSION: &str = "x-ms-session-id";
const CORRELATION: &str = "x-ms-correlation-id";
const OUTCOME: &str = "x-ms-durable-outcome";

/// Makes the answers to one request.
pub(crate) struct AgentReply<'a> {
    pub(crate) format: AnswerFormat,
    pub(crate) uses_old_names: bool,
    /// The conversation, in the form that the caller can send again.
    pub(crate) session_id: Option<&'a str>,
}

impl AgentReply<'_> {
    /// The app took the request, and the caller does not wait.
    pub(crate) fn accepted(&self, message: &str, correlation_id: &str) -> HttpReply {
        let mut payload = self.payload("accepted", message, correlation_id);
        payload.insert("response".to_owned(), "Agent request accepted".into());
        let mut reply = self.reply(StatusCode::ACCEPTED, &payload);
        self.add_correlation(&mut reply, correlation_id);
        reply
    }

    /// The agent ended, or the caller waited long enough.
    pub(crate) fn finished(
        &self,
        message: &str,
        correlation_id: &str,
        answer: &RunAnswer,
    ) -> HttpReply {
        let end = End::of(&answer.response);
        let is_timeout = end.is_timeout();
        let mut payload = self.payload(end.status, message, correlation_id);
        payload.insert("response".to_owned(), end.response.into());
        if let Some(count) = answer.message_count {
            both(&mut payload, "messageCount", "message_count", &count.into());
        }
        if !is_timeout {
            let mut response = serde_json::to_value(&answer.response).unwrap_or_default();
            if let (Some(value), Some(response)) = (&answer.value, response.as_object_mut()) {
                response.insert("value".to_owned(), value.clone());
            }
            both(&mut payload, "agentResponse", "agent_response", &response);
        }
        if let Some(error) = end.error {
            payload.insert("error".to_owned(), error.into());
            both(&mut payload, "errorCode", "error_code", &end.code.into());
        }
        let mut reply = self.reply(end.http, &payload);
        self.add_correlation(&mut reply, correlation_id);
        if let Some(outcome) = end.outcome {
            if self.format == AnswerFormat::Text {
                reply.headers.push((OUTCOME, outcome.clone()));
            } else {
                payload.insert("outcome".to_owned(), outcome.into());
                reply.body = Value::Object(payload).to_string();
            }
        }
        reply
    }

    /// A text has no place for the id, and a caller without the answer needs it to ask again.
    fn add_correlation(&self, reply: &mut HttpReply, correlation_id: &str) {
        if self.format == AnswerFormat::Text && HeaderValue::from_str(correlation_id).is_ok() {
            let id = correlation_id.to_owned();
            reply.headers.push((CORRELATION, id));
        }
    }

    /// The app refuses the request.
    pub(crate) fn refused(&self, error: &RequestError) -> HttpReply {
        let mut payload = JsonMap::new();
        payload.insert("error".to_owned(), error.message().into());
        self.reply(error.status(), &payload)
    }

    fn payload(&self, status: &str, message: &str, correlation_id: &str) -> JsonMap {
        let mut payload = JsonMap::new();
        payload.insert("status".to_owned(), status.into());
        payload.insert("message".to_owned(), message.into());
        let session = json!(self.session_id);
        both(&mut payload, "sessionId", "session_id", &session);
        let id = correlation_id.into();
        both(&mut payload, "correlationId", "correlation_id", &id);
        payload
    }

    fn reply(&self, status: StatusCode, payload: &JsonMap) -> HttpReply {
        let mut reply = match self.format {
            AnswerFormat::Json => HttpReply::json(status, &json!(payload)),
            AnswerFormat::Text => HttpReply::text(status, text_of(payload)),
        };
        if self.format == AnswerFormat::Text
            // An id with other signs cannot be in a header. The caller chose it, so the caller knows it.
            && let Some(id) = self.session_id.filter(|id| HeaderValue::from_str(id).is_ok())
        {
            reply.headers.push((SESSION, id.to_owned()));
        }
        if self.uses_old_names {
            old_names::add_hint(&mut reply);
        }
        reply
    }
}

/// Older callers read the second name.
fn both(payload: &mut JsonMap, name: &str, old_name: &str, value: &Value) {
    payload.insert(name.to_owned(), value.clone());
    payload.insert(old_name.to_owned(), value.clone());
}

/// The one text of an answer: the answer of the agent also when it is empty, else the first text that says something.
fn text_of(payload: &JsonMap) -> String {
    let text = |name: &str| payload.get(name).and_then(Value::as_str);
    if text("status") == Some("success")
        && let Some(response) = text("response")
    {
        return response.to_owned();
    }
    let mut texts = ["response", "error", "message"]
        .into_iter()
        .filter_map(text);
    let found = texts.find(|text| !text.is_empty());
    found.map_or_else(|| json!(payload).to_string(), str::to_owned)
}
