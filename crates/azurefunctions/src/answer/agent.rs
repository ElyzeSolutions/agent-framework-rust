//! The answer to a request to an agent.

use agent_framework_core::types::{AgentResponse, ContentKind, JsonMap, Role};
use http::{HeaderValue, StatusCode};
use serde_json::{Value, json};

use super::{HttpReply, old_names};
use crate::{AnswerFormat, RequestError};

const SESSION: &str = "x-ms-session-id";
const OUTCOME: &str = "x-ms-durable-outcome";
/// The codes of a caller that did not get the answer of the agent.
const TIMEOUT: &str = "response_timeout";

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
        self.reply(StatusCode::ACCEPTED, &payload)
    }

    /// The agent ended, or the caller waited long enough.
    pub(crate) fn finished(
        &self,
        message: &str,
        correlation_id: &str,
        answer: &AgentResponse,
        message_count: Option<usize>,
    ) -> HttpReply {
        let end = End::of(answer);
        let is_timeout = end.is_timeout();
        let mut payload = self.payload(end.status, message, correlation_id);
        payload.insert("response".to_owned(), end.response.into());
        if let Some(count) = message_count {
            both(&mut payload, "messageCount", "message_count", &count.into());
        }
        if !is_timeout {
            let answer = serde_json::to_value(answer).unwrap_or_default();
            both(&mut payload, "agentResponse", "agent_response", &answer);
        }
        if let Some(error) = end.error {
            payload.insert("error".to_owned(), error.into());
            both(&mut payload, "errorCode", "error_code", &end.code.into());
        }
        let mut reply = self.reply(end.http, &payload);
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

/// How a turn ended, for its caller.
struct End {
    status: &'static str,
    http: StatusCode,
    response: Option<String>,
    error: Option<String>,
    code: Option<String>,
    outcome: Option<String>,
}

impl End {
    fn of(answer: &AgentResponse) -> Self {
        let note = |name: &str| {
            let value = answer.additional_properties.get(name);
            value.and_then(Value::as_str)
        };
        let is_gone = match note("durable_status") {
            Some("error") => false,
            Some("already_completed") => true,
            _ => {
                return Self {
                    status: "success",
                    http: StatusCode::OK,
                    response: Some(answer.text()),
                    error: None,
                    code: None,
                    outcome: None,
                };
            }
        };
        let (message, code) = error_of(answer).unzip();
        let code = code.flatten();
        if code.as_deref() == Some(TIMEOUT) {
            return Self {
                status: "timeout",
                // The turn goes on. An error would make callers send it again, and the agent would do its work twice.
                http: StatusCode::ACCEPTED,
                response: Some("Agent is still processing or timed out...".to_owned()),
                error: None,
                code,
                outcome: None,
            };
        }
        let message = message.flatten().filter(|text| !text.is_empty());
        let message = message.or_else(|| Some(answer.text()).filter(|text| !text.is_empty()));
        Self {
            status: if is_gone {
                "completed_unavailable"
            } else {
                "error"
            },
            http: if is_gone {
                StatusCode::GONE
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            },
            response: None,
            error: Some(message.unwrap_or_else(|| "Agent execution failed.".to_owned())),
            code,
            outcome: note("durable_outcome")
                .filter(|_| is_gone)
                .map(str::to_owned),
        }
    }

    fn is_timeout(&self) -> bool {
        self.status == "timeout"
    }
}

/// The first error of the answer. An error of a tool is no error of the turn.
fn error_of(answer: &AgentResponse) -> Option<(Option<String>, Option<String>)> {
    let messages = answer.messages.iter();
    let mut parts = messages
        .filter(|message| message.role != Role::TOOL)
        .flat_map(|message| &message.contents);
    parts.find_map(|part| match &part.kind {
        ContentKind::Error(error) => Some((error.message.clone(), error.error_code.clone())),
        _ => None,
    })
}
