//! `HttpRequestAction`: the handler of the program sends a request.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_transport::{TransportError, TransportErrorKind};

use super::agent::add;
use super::fields::Fields;
use super::term::Term;
use crate::http::{HttpRequestHandler, HttpRequestInfo, HttpRequestResult, without_secrets};
use crate::value::{Record, Value};
use crate::workflow::{Action, Call, Services, Step};

/// Sends one request.
pub(super) struct SendRequest {
    handler: Arc<dyn HttpRequestHandler>,
    method: Term,
    url: Term,
    headers: Vec<(String, Term)>,
    query: Vec<(String, Term)>,
    body: Body,
    timeout: Term,
    conversation: Term,
    connection: Term,
    response: Option<String>,
    response_headers: Option<String>,
}

enum Body {
    None,
    Json(Term),
    Raw(Term, Term),
}

impl Body {
    fn read(fields: Fields<'_>) -> Result<Self> {
        let Some(body) = fields.get("body") else {
            return Ok(Self::None);
        };
        let Some(body) = body.as_record().map(|record| Fields { record, ..fields }) else {
            let text = "the field 'body' must be a map with a 'kind' (json, raw), or not there";
            return Err(fields.error(text));
        };
        let Some((_, kind)) = body.first(&["kind", "$kind"]) else {
            let text = "the field 'body' has no 'kind'. Use 'json' or 'raw', or leave 'body' out";
            return Err(fields.error(text));
        };
        match kind.to_text().as_ref() {
            "none" | "NoRequestContent" => Ok(Self::None),
            "json" | "JsonRequestContent" => {
                let content = body.term("content")?;
                Ok(content.map_or(Self::None, Self::Json))
            }
            "raw" | "RawRequestContent" => Ok(Self::Raw(
                body.term_or_blank("content")?,
                body.term_or_blank("contentType")?,
            )),
            other => Err(fields.error(format!(
                "the field 'body.kind' has the unsupported value '{other}'. Use json, raw, JsonRequestContent, RawRequestContent or NoRequestContent"
            ))),
        }
    }

    /// The text of the body and its type.
    fn now(&self, call: &Call) -> Result<(Option<String>, Option<String>)> {
        Ok(match self {
            Self::None => (None, None),
            Self::Json(content) => {
                let text = content.value(&call.state)?.to_json_text();
                (Some(text), Some("application/json".to_owned()))
            }
            Self::Raw(content, kind) => {
                let content = content.value(&call.state)?;
                let content = (!content.is_blank()).then(|| content.to_text().into_owned());
                let kind = kind.text(&call.state)?;
                let default = content.is_some().then(|| "text/plain".to_owned());
                let kind = if kind.is_empty() { default } else { Some(kind) };
                (content, kind)
            }
        })
    }
}

/// The fields of a map. Each one can be a formula.
pub(super) fn pairs(fields: Fields<'_>, name: &str) -> Result<Vec<(String, Term)>> {
    match fields.term(name)? {
        None => Ok(Vec::new()),
        Some(Term::Record(pairs)) => Ok(pairs),
        Some(_) => Err(fields.error(format!("the field '{name}' must be a map"))),
    }
}

/// The texts of the headers now, without empty ones.
pub(super) fn headers(headers: &[(String, Term)], call: &Call) -> Result<Vec<(String, String)>> {
    let mut texts = Vec::with_capacity(headers.len());
    for (name, value) in headers.iter().filter(|(name, _)| !name.is_empty()) {
        let text = value.text(&call.state)?;
        if !text.is_empty() {
            texts.push((name.clone(), text));
        }
    }
    Ok(texts)
}

/// The text of a field now. An empty one is not there.
pub(super) fn optional(term: &Term, call: &Call) -> Result<Option<String>> {
    Ok(Some(term.text(&call.state)?).filter(|text| !text.is_empty()))
}

/// The name of `connection`, or a term without a value.
pub(super) fn connection(fields: Fields<'_>) -> Result<Term> {
    match fields.inner("connection") {
        Some(connection) => connection.term_or_blank("name"),
        None => Ok(Term::Fixed(Value::Blank)),
    }
}

impl SendRequest {
    /// Reads the fields of the action.
    pub(super) fn read(fields: Fields<'_>, services: &Services) -> Result<Self> {
        let handler = services.http.as_ref().ok_or_else(|| {
            let text = format!(
                "Workflow defines HttpRequestAction '{}' but no http_request_handler was supplied to WorkflowFactory",
                fields.id
            );
            Error::new(ErrorKind::WorkflowValidation, text)
        })?;
        Ok(Self {
            handler: Arc::clone(handler),
            method: fields.term_or_blank("method")?,
            url: fields.term_or_blank("url")?,
            headers: pairs(fields, "headers")?,
            query: pairs(fields, "queryParameters")?,
            body: Body::read(fields)?,
            timeout: fields.term_or_blank("requestTimeoutInMilliseconds")?,
            conversation: fields.term_or_blank("conversationId")?,
            connection: connection(fields)?,
            response: fields.variable("response")?,
            response_headers: fields.variable("responseHeaders")?,
        })
    }

    fn request(&self, call: &Call) -> Result<HttpRequestInfo> {
        let state = &call.state;
        let method = self.method.text(state)?.to_uppercase();
        let url = match self.url.value(state)? {
            Value::Text(url) if !url.is_empty() => url,
            _ => return Err(super::invalid("The 'url' of a request has no text")),
        };
        let mut query = Vec::with_capacity(self.query.len());
        for (name, value) in self.query.iter().filter(|(name, _)| !name.is_empty()) {
            let value = value.value(state)?;
            if !value.is_blank() {
                query.push((name.clone(), value.to_text().into_owned()));
            }
        }
        let (body, body_content_type) = self.body.now(call)?;
        Ok(HttpRequestInfo {
            method: Some(method)
                .filter(|one| !one.is_empty())
                .unwrap_or_else(|| "GET".to_owned()),
            url,
            headers: headers(&self.headers, call)?,
            query_parameters: query,
            body,
            body_content_type,
            timeout: milliseconds(&self.timeout.value(state)?),
            connection_name: optional(&self.connection, call)?,
        })
    }

    fn keep(
        &self,
        call: &mut Call,
        conversation: Option<&str>,
        answer: HttpRequestResult,
    ) -> Result<()> {
        if let Some(path) = &self.response {
            let json = serde_json::from_str::<serde_json::Value>(&answer.body);
            let value = match json {
                Ok(json) => json.into(),
                Err(_) if answer.body.is_empty() => Value::Blank,
                Err(_) => answer.body.as_str().into(),
            };
            call.state.set(path, value)?;
        }
        if let Some(path) = &self.response_headers {
            call.state.set(path, folded(&answer.headers))?;
        }
        match conversation {
            Some(id) if !answer.body.is_empty() => {
                add(call, Some(id), &Message::assistant(answer.body))
            }
            _ => Ok(()),
        }
    }
}

/// The time of a request. A value that is no positive whole number sets none.
fn milliseconds(value: &Value) -> Option<Duration> {
    let number = match value {
        Value::Number(number) => number.as_i64(),
        value => value.to_text().trim().parse().ok(),
    };
    let number = u64::try_from(number?).ok()?;
    (number > 0).then(|| Duration::from_millis(number))
}

/// One field for each name, with the values in one line.
fn folded(headers: &[(String, String)]) -> Value {
    let mut all = Record::new();
    let mut places: HashMap<String, (String, Vec<&str>)> = HashMap::new();
    for (name, value) in headers {
        let place = places.entry(name.to_lowercase());
        place
            .or_insert_with(|| (name.clone(), Vec::new()))
            .1
            .push(value);
    }
    if places.is_empty() {
        return Value::Blank;
    }
    for (name, _) in headers {
        if let Some((name, values)) = places.remove(&name.to_lowercase()) {
            all.insert(name, values.join(","));
        }
    }
    all.into()
}

/// True when the error or one of its causes is a time that ended.
fn is_timeout(error: &Error) -> bool {
    let first: &(dyn std::error::Error + 'static) = error;
    let mut causes = std::iter::successors(Some(first), |error| error.source());
    causes.any(|cause| {
        let cause = cause as &(dyn std::error::Error + 'static);
        cause
            .downcast_ref::<Error>()
            .is_some_and(|one| one.kind() == ErrorKind::TimedOut)
            || cause
                .downcast_ref::<TransportError>()
                .is_some_and(|one| one.kind() == TransportErrorKind::TimedOut)
            || cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|one| one.kind() == std::io::ErrorKind::TimedOut)
            || cause.is::<tokio::time::error::Elapsed>()
    })
}

/// The error of the run. Its text has no part of the answer and nothing secret of the request. The cause is in the chain.
fn about(url: &str, error: Error) -> Error {
    let url = without_secrets(url);
    let text = if is_timeout(&error) {
        format!("HTTP request to '{url}' timed out.")
    } else {
        format!("HTTP request to '{url}' failed: {:?}", error.kind())
    };
    Error::new(ErrorKind::Workflow, text).with_source(error)
}

impl Action for SendRequest {
    async fn run(&self, call: &mut Call) -> Result<Option<Step>> {
        let request = self.request(call)?;
        let conversation = optional(&self.conversation, call)?;
        let url = request.url.clone();
        let answer = self.handler.send(request).await;
        let answer = answer.map_err(|error| match error.kind() {
            ErrorKind::Cancelled => error,
            _ => about(&url, error),
        })?;
        if !answer.is_success() {
            let text = format!(
                "HTTP request to '{}' failed with status code {}.",
                without_secrets(&url),
                answer.status
            );
            return Err(Error::new(ErrorKind::Workflow, text));
        }
        self.keep(call, conversation.as_deref(), answer)?;
        Ok(Some(Step::Done))
    }
}
