//! A request to an agent.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use super::body::{self, AnswerFormat};
use super::{HttpRequest, flag, wait};
use crate::RequestError;

const SESSION: &str = "sessionId";
/// The names of older callers.
const OLD_SESSIONS: [&str; 2] = ["session_id", "thread_id"];
/// A longer id is no id. The scheduler has it in the address of each message.
const LONGEST_SESSION: usize = 256;
const CORRELATION: &str = "correlationId";
const LONGEST_CORRELATION: usize = 100;

/// A request to run an agent.
///
/// `Debug` shows no text of the caller.
#[derive(Clone)]
#[non_exhaustive]
pub struct AgentCall {
    /// The text for the agent. It can be blank, and then the app refuses it.
    pub message: String,
    /// The conversation. `None`: a new one.
    pub session_id: Option<String>,
    /// The caller's name for this request, in `correlationId` of the body or the query. A caller that sends a request again with the
    /// same name in the same conversation gets the answer of the first one, and the agent does not run again.
    pub correlation_id: Option<String>,
    /// The caller waits for the answer. Without a word about it, the caller waits.
    pub wait_for_response: bool,
    /// The form of the answer over HTTP.
    pub format: AnswerFormat,
    /// The caller used an old name of a field.
    pub uses_old_names: bool,
    /// The agent may call its tools.
    pub enable_tool_calls: bool,
    /// The JSON form that the caller wants from the model.
    pub response_format: Option<Value>,
}

/// A request to an agent that is not valid, with the form of the answer.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Refusal {
    /// The reason.
    pub error: RequestError,
    /// The form of the answer over HTTP.
    pub format: AnswerFormat,
    /// The caller used an old name of a field.
    pub uses_old_names: bool,
}

impl AgentCall {
    /// Reads a request with a body of at most `limit` bytes: a JSON object, or only the text for the agent.
    ///
    /// # Errors
    ///
    /// The body is too large, or is no JSON although its type says so. Two values of one field do not agree. The caller wants another
    /// role than `user`.
    pub fn read(request: &HttpRequest, limit: usize) -> Result<Self, Refusal> {
        let in_query = |name: &str| !blank(request.query.get(name).map(String::as_str));
        let mut uses_old_names = old_names().any(in_query);
        let refuse = |error, format, uses_old_names| Refusal {
            error,
            format,
            uses_old_names,
        };
        let body = body::read(request, limit)
            .map_err(|error| refuse(error, AnswerFormat::Json, uses_old_names))?;
        uses_old_names |= old_names().any(|name| text_of(body.fields.get(name)).is_some());
        Self::of(request, &body, uses_old_names)
    }

    fn of(request: &HttpRequest, body: &body::Body, uses_old_names: bool) -> Result<Self, Refusal> {
        let format = body.format;
        let read = || -> Result<Self, RequestError> {
            let session_id = session_id(request, &body.fields)?;
            let wait_for_response = wait::read(request, &body.fields)?.unwrap_or(true);
            check_role(&body.fields)?;
            let tools = body.fields.get("enable_tool_calls");
            let form = body.fields.get("response_format");
            Ok(Self {
                message: body.message.clone(),
                session_id,
                correlation_id: correlation_id(request, &body.fields)?,
                wait_for_response,
                format,
                uses_old_names,
                enable_tool_calls: tools
                    .is_none_or(|value| value.is_null() || flag::of_json(value).unwrap_or(false)),
                response_format: form.filter(|value| !value.is_null()).cloned(),
            })
        };
        read().map_err(|error| Refusal {
            error,
            format,
            uses_old_names,
        })
    }

    /// The text has at least one sign.
    ///
    /// # Errors
    ///
    /// The text is blank.
    pub fn check_message(&self) -> Result<(), RequestError> {
        if self.message.trim().is_empty() {
            return Err(RequestError::new("Message is required"));
        }
        Ok(())
    }

    /// The JSON form of the request for the agent.
    pub(crate) fn to_request(&self, correlation_id: &str) -> Value {
        let mut request = json!({
            "message": self.message,
            "role": "user",
            "correlationId": correlation_id,
            "request_response_format": self.format.as_str(),
            "enable_tool_calls": self.enable_tool_calls,
            "wait_for_response": self.wait_for_response,
        });
        if let (Some(form), Some(request)) = (&self.response_format, request.as_object_mut()) {
            request.insert("response_format".to_owned(), form.clone());
        }
        request
    }
}

impl std::fmt::Debug for AgentCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentCall")
            .field("message_bytes", &self.message.len())
            .field("has_session", &self.session_id.is_some())
            .field("wait_for_response", &self.wait_for_response)
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

fn old_names() -> impl Iterator<Item = &'static str> {
    OLD_SESSIONS.into_iter().chain([wait::OLD_NAME])
}

fn blank(text: Option<&str>) -> bool {
    text.is_none_or(|text| text.trim().is_empty())
}

/// The text of a field. A number is a text, too; a blank text is none.
fn text_of(value: Option<&Value>) -> Option<String> {
    let text = match value? {
        Value::Null => return None,
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    (!text.trim().is_empty()).then_some(text)
}

/// All names in all places must agree. The error names only the places: the ids themselves can be private.
fn session_id(request: &HttpRequest, fields: &JsonMap) -> Result<Option<String>, RequestError> {
    let mut found: Vec<(String, String)> = Vec::new();
    for name in [SESSION].into_iter().chain(OLD_SESSIONS) {
        if let Some(value) = text_of(fields.get(name)) {
            found.push((format!("{name} in the request body"), value));
        }
        if let Some(value) = request
            .query
            .get(name)
            .filter(|value| !value.trim().is_empty())
        {
            found.push((format!("{name} in the query string"), value.clone()));
        }
    }
    let Some((_, first)) = found.first() else {
        return Ok(None);
    };
    if found.iter().any(|(_, value)| value != first) {
        let places: Vec<_> = found.iter().map(|(place, _)| place.as_str()).collect();
        return Err(RequestError::new(format!(
            "Conflicting session identifiers supplied: {}",
            places.join(", ")
        )));
    }
    check_session(first)?;
    Ok(Some(first.clone()))
}

fn correlation_id(request: &HttpRequest, fields: &JsonMap) -> Result<Option<String>, RequestError> {
    let in_query = request.query.get(CORRELATION).cloned();
    let in_body = text_of(fields.get(CORRELATION));
    let id = match (in_query.filter(|id| !id.trim().is_empty()), in_body) {
        (Some(query), Some(body)) if query != body => {
            return Err(RequestError::new(format!(
                "{CORRELATION} in the query string and in the request body must match."
            )));
        }
        (query, body) => query.or(body),
    };
    let is_valid = |id: &String| {
        id.len() <= LONGEST_CORRELATION && id.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
    };
    if id.as_ref().is_some_and(|id| !is_valid(id)) {
        return Err(RequestError::new(format!(
            "{CORRELATION} must have at most {LONGEST_CORRELATION} printable ASCII characters and no space."
        )));
    }
    Ok(id)
}

/// The id comes back in a header and is the address of an entity.
pub(crate) fn check_session(id: &str) -> Result<(), RequestError> {
    if id.chars().count() > LONGEST_SESSION {
        return Err(RequestError::new(format!(
            "Invalid session ID: it has more than {LONGEST_SESSION} characters."
        )));
    }
    if id.chars().any(char::is_control) {
        return Err(RequestError::new(
            "Invalid session ID: it has a control character.",
        ));
    }
    Ok(())
}

/// A caller is a user. With another role, the text of a caller would be an instruction for the agent.
fn check_role(fields: &JsonMap) -> Result<(), RequestError> {
    let role = text_of(fields.get("role"));
    if role.is_none_or(|role| role.trim().eq_ignore_ascii_case("user")) {
        return Ok(());
    }
    Err(RequestError::new("The role of a caller is 'user'."))
}
