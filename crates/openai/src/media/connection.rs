//! The way from a client of this module to the service.

use std::future;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{ModelCallInfo, StopToken};
use agent_framework_media::ServiceInfo;
use agent_framework_transport::{TransportError, TransportRequest, TransportResponse};
use http::header::{CONTENT_TYPE, HeaderValue};
use http::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::form::Form;
use crate::client::{EVENTS, JSON, Sender, describe_call};
use crate::errors::of_service;
use crate::response::{RawJson, ServiceError, no_answer};

pub(super) struct Connection {
    pub(super) sender: Sender,
    pub(super) info: ServiceInfo,
    /// What the client does, for the text of an error.
    work: &'static str,
}

/// The answer to a question about one thing: the thing, or nothing when the service does not have it.
pub(super) type Found<T> = Result<Option<T>>;

/// What a request of the program says about its call.
#[derive(Clone, Copy)]
pub(super) struct Call<'a> {
    pub(super) extra: &'a JsonMap,
    info: &'a ModelCallInfo,
    accept: &'static str,
}

impl<'a> Call<'a> {
    /// A call whose answer is JSON.
    pub(super) fn new(extra: &'a JsonMap, info: &'a ModelCallInfo) -> Self {
        Self {
            extra,
            info,
            accept: JSON,
        }
    }

    /// The answer has events.
    pub(super) fn events(self) -> Self {
        self.accept(EVENTS)
    }

    /// The answer has this media type.
    pub(super) fn accept(self, accept: &'static str) -> Self {
        Self { accept, ..self }
    }

    fn describe(self, out: &mut TransportRequest) {
        describe_call(out, self.info, self.accept == EVENTS, self.accept);
    }
}

impl Connection {
    pub(super) fn new(sender: Sender, work: &'static str) -> Self {
        let info = ServiceInfo {
            provider: Some(sender.service.provider.to_owned()),
            url: sender.service.url.clone(),
            default_model: sender.service.model.clone(),
        };
        Self { sender, info, work }
    }

    /// The model of a request.
    pub(super) fn model<'a>(&'a self, own: Option<&'a str>) -> Result<&'a str> {
        let own = own.filter(|name| !name.is_empty());
        own.or(self.sender.service.model.as_deref())
            .ok_or_else(|| wrong("model is required"))
    }

    /// A request with a JSON body.
    pub(super) fn post(
        &self,
        path: &str,
        model: Option<&str>,
        body: &JsonMap,
        call: Call<'_>,
    ) -> Result<TransportRequest> {
        let mut out = self
            .sender
            .post(path, model, serde_json::to_vec(body)?, call.extra)?;
        call.describe(&mut out);
        Ok(out)
    }

    /// A request with a form.
    pub(super) fn post_form(
        &self,
        path: &str,
        model: Option<&str>,
        form: Form,
        call: Call<'_>,
    ) -> Result<TransportRequest> {
        let (kind, body) = form.finish();
        let mut out = self.sender.post(path, model, body, call.extra)?;
        let kind = HeaderValue::from_str(&kind).map_err(Error::other)?;
        out.headers.insert(CONTENT_TYPE, kind);
        call.describe(&mut out);
        Ok(out)
    }

    /// A request without a body.
    pub(super) fn ask(
        &self,
        method: Method,
        path: &str,
        query: Vec<(String, String)>,
        call: Call<'_>,
    ) -> Result<TransportRequest> {
        let sender = &self.sender;
        let mut out = sender.request(method, path, query, Vec::new(), call.extra)?;
        call.describe(&mut out);
        Ok(out)
    }

    pub(super) async fn send(&self, request: TransportRequest) -> Result<TransportResponse> {
        let answer = self.sender.send(request).await;
        answer.map_err(|error| self.explain(error))
    }

    /// Reads the whole body of an answer.
    pub(super) async fn body(&self, answer: TransportResponse) -> Result<RawJson> {
        let body = self.sender.body(answer).await;
        body.map(RawJson).map_err(|error| self.explain(error))
    }

    /// Sends a request whose answer is JSON.
    pub(super) async fn json<T: DeserializeOwned>(&self, request: TransportRequest) -> Result<T> {
        let body = self.body(self.send(request).await?).await?;
        body.parse().map_err(|error| self.explain(error))
    }

    /// Asks for one thing, or deletes it. It is no error when the service does not have it.
    pub(super) async fn found(&self, request: TransportRequest) -> Found<Value> {
        match self.sender.send(request).await {
            Ok(answer) => {
                let body = self.body(answer).await?;
                // Some services answer to the end of a file with an empty body.
                let is_empty = body.as_bytes().trim_ascii().is_empty();
                let body = if is_empty {
                    Ok(Value::Null)
                } else {
                    body.parse()
                };
                body.map(Some).map_err(|error| self.explain(error))
            }
            Err(error) if is_missing(&error) => Ok(None),
            Err(error) => Err(self.explain(error)),
        }
    }

    /// The error for a body that breaks.
    pub(super) fn broken(&self, error: TransportError) -> Error {
        self.explain(no_answer(error))
    }

    /// Says what the client did, because it did not ask a chat model.
    pub(super) fn explain(&self, error: Error) -> Error {
        of_service(error, self.work)
    }
}

fn is_missing(error: &Error) -> bool {
    let cause = error.downcast_ref::<ServiceError>();
    cause.and_then(|cause| cause.status) == Some(StatusCode::NOT_FOUND)
}

/// Works until the stop. After the stop, nothing begins: a file that nobody wants to delete any more stays.
pub(super) async fn until_stop<T>(
    stop: &StopToken,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    if stop.is_stopped() {
        return stop.guard(future::pending()).await;
    }
    stop.guard(work).await
}

/// The caller asked for something that cannot be.
pub(super) fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text.into())
}

/// The open options that go into the body.
pub(super) fn body_fields(extra: &JsonMap) -> impl Iterator<Item = (&String, &Value)> {
    let about_request = ["extra_headers", "extra_query", "timeout"];
    let is_field = move |(name, _): &(&String, &Value)| !about_request.contains(&name.as_str());
    extra.iter().filter(is_field)
}

/// The fields of a body: the known ones that are set, and then the open ones, which win.
pub(super) fn fields<const N: usize>(
    known: [(&str, Option<Value>); N],
    extra: &JsonMap,
) -> JsonMap {
    let known = known.into_iter();
    let mut fields: JsonMap = known
        .filter_map(|(name, value)| Some((name.to_owned(), value?)))
        .collect();
    for (name, value) in body_fields(extra) {
        fields.insert(name.clone(), value.clone());
    }
    // An open `null` takes a field away.
    fields.retain(|_, value| !value.is_null());
    fields
}

/// An id as a part of a path.
pub(super) fn part(id: &str) -> Result<String> {
    agent_framework_media::files::check_id(id)?;
    // A name of only dots would mean another folder.
    if id.bytes().all(|byte| byte == b'.') {
        return Err(wrong("An id cannot have only dots."));
    }
    Ok(agent_framework_transport::encoded(id))
}
