//! One call: from the request to the start of the answer.

use std::fmt;
use std::time::Duration;

use agent_framework_core::telemetry::{features, mark_feature_used, names};
use agent_framework_core::types::{ContinuationToken, Error, ErrorKind, Result};
use agent_framework_core::{ChatOptions, ChatRequest, ChatStream, Delivery};
use agent_framework_transport::{HeaderNames, TransportRequest};
use http::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use http::{Method, StatusCode};
use serde_json::Value;
use tracing::Span;

use super::{Inner, wire};
use crate::request::local_shell_name;
use crate::response::{AnswerContext, no_answer, read_body, read_events, service_error};

/// An answer can hold images.
const LONGEST_BODY: usize = 256 * 1024 * 1024;
const LONGEST_ERROR: usize = 1024 * 1024;

/// Headers for one call. Put them into the values of the run: `Values::new().with(ExtraHeaders(headers))`.
#[derive(Clone, Default)]
pub struct ExtraHeaders(pub HeaderMap);

/// A value can be a credential, so only the names are shown.
impl fmt::Debug for ExtraHeaders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = HeaderNames(&self.0);
        f.debug_tuple("ExtraHeaders").field(&names).finish()
    }
}

impl Inner {
    /// Sends the request and waits for the head of the answer.
    pub(super) async fn open(&self, request: ChatRequest) -> Result<ChatStream> {
        let streamed = request.delivery == Delivery::Streamed;
        let (request, mut context) = self.write(request)?;
        mark_feature_used(features::OPENAI);
        // Only the span of a request to a model has this field. Any other span ignores it.
        Span::current().record(names::OPENAI_API_TYPE, "responses");
        let answer = self.transport.send(request).await;
        let answer = answer.map_err(|error| self.explain(no_answer(error)))?;
        if !answer.status.is_success() {
            return Err(self
                .refusal(answer.status, &answer.headers, answer.body)
                .await);
        }
        context.headers = answer.headers;
        if streamed {
            return Ok(read_events(answer.body, context));
        }
        let body = answer.body.read(LONGEST_BODY).await;
        let body = body.map_err(|error| self.explain(no_answer(error)))?;
        read_body(&body, &context).map(ChatStream::from_response)
    }

    async fn refusal(
        &self,
        status: StatusCode,
        headers: &HeaderMap,
        body: agent_framework_transport::Body,
    ) -> Error {
        // The status says enough when the body breaks.
        let body = body.read(LONGEST_ERROR).await.unwrap_or_default();
        self.explain(service_error(status, headers, &body))
    }

    /// Writes the HTTP request. After it, nothing holds the messages any more.
    fn write(&self, request: ChatRequest) -> Result<(TransportRequest, AnswerContext)> {
        let options = &request.options;
        let streamed = request.delivery == Delivery::Streamed;
        let mut context = AnswerContext {
            store: options
                .store
                .or_else(|| options.extra.get("store")?.as_bool()),
            local_shell: local_shell_name(&options.tools).map(str::to_owned),
            ..AnswerContext::default()
        };
        let mut query = extra_query(options)?;
        let mut model = None;
        let mut out = if let Some(token) = &options.continuation_token {
            options.validate()?;
            let id = response_id(token.0.get("response_id"))?;
            context.continues = Some(id.to_owned());
            let path = format!("responses/{}", wire::encoded(id));
            if streamed {
                query.insert(0, ("stream".to_owned(), "true".to_owned()));
                query.extend(position(token)?);
            }
            TransportRequest::new(Method::GET, self.path(path, &query), Vec::new())
        } else {
            let body = self.prepare(&request)?;
            let name = body.fields.get("model").and_then(Value::as_str);
            model = name.map(str::to_owned);
            let path = self.path("responses".to_owned(), &query);
            let mut out = TransportRequest::new(Method::POST, path, body.to_bytes()?);
            let json = HeaderValue::from_static("application/json");
            out.headers.insert(CONTENT_TYPE, json);
            out
        };
        let accept = if streamed {
            "text/event-stream"
        } else {
            "application/json"
        };
        out.headers.insert(ACCEPT, HeaderValue::from_static(accept));
        add_headers(&mut out.headers, &request)?;
        let model = model.or_else(|| options.model.clone().or_else(|| self.service.model.clone()));
        context.model.clone_from(&model);
        out.call.model = model.map(Into::into);
        out.call.streamed = streamed;
        out.call.run_id = Some(request.call.run_id).filter(|id| !id.is_empty());
        out.call.call_index = Some(request.call.index).filter(|index| *index > 0);
        out.call.deadline = request.call.deadline;
        out.call.idle_timeout = timeout(options)?.or(self.idle_timeout);
        out.call.context = request.call.values.typed().clone();
        Ok((out, context))
    }

    fn path(&self, path: String, query: &[(String, String)]) -> String {
        let mut all: Vec<_> = query
            .iter()
            .map(|(name, value)| format!("{}={}", wire::encoded(name), wire::encoded(value)))
            .collect();
        // A version of this one call wins.
        if !query.iter().any(|(name, _)| name == "api-version") {
            all.extend(self.query.clone());
        }
        if all.is_empty() {
            path
        } else {
            format!("{path}?{}", all.join("&"))
        }
    }

    /// Helps with a mistake that many programs make at Azure.
    fn explain(&self, error: Error) -> Error {
        let endpoint = self.service.azure_endpoint.as_deref().unwrap_or_default();
        let is_doubled = endpoint.trim_end_matches('/').ends_with("/openai/v1");
        if !is_doubled || error.kind() != ErrorKind::ChatClient {
            return error;
        }
        let text = format!(
            "{} If you are using Azure OpenAI key auth, pass the resource endpoint without '/openai/v1' to 'azure_endpoint', or \
             pass the full '/openai/v1' URL via 'base_url' instead.",
            error.message()
        );
        Error::new(ErrorKind::ChatClient, text).with_source(error)
    }
}

fn response_id(id: Option<&Value>) -> Result<&str> {
    // A name of only dots would mean another folder.
    let id = id
        .and_then(Value::as_str)
        .filter(|id| id.bytes().any(|byte| byte != b'.'));
    id.ok_or_else(|| wrong("continuation_token requires a response_id."))
}

/// Where a stream goes on: after the event with this number. A token without it asks for the whole stream.
fn position(token: &ContinuationToken) -> Result<Option<(String, String)>> {
    let Some(number) = token.0.get("sequence_number").filter(|it| !it.is_null()) else {
        return Ok(None);
    };
    let number = number.as_u64();
    let number = number.ok_or_else(|| wrong("The sequence_number of a token must be a number."))?;
    Ok(Some(("starting_after".to_owned(), number.to_string())))
}

/// The open option `extra_query`: more parameters of the address, for example for a gateway.
fn extra_query(options: &ChatOptions) -> Result<Vec<(String, String)>> {
    let refused = || wrong("extra_query must be a mapping with texts, numbers or booleans.");
    let fields = match options.extra.get("extra_query") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Object(fields)) => fields,
        Some(_) => return Err(refused()),
    };
    let fields = fields.iter().filter(|(_, value)| !value.is_null());
    let mut query = fields
        .map(|(name, value)| match value {
            Value::String(text) => Ok((name.clone(), text.clone())),
            Value::Number(_) | Value::Bool(_) => Ok((name.clone(), value.to_string())),
            _ => Err(refused()),
        })
        .collect::<Result<Vec<_>>>()?;
    query.sort_unstable();
    Ok(query)
}

/// Headers of this one call: in its values, or in the open options.
fn add_headers(headers: &mut HeaderMap, request: &ChatRequest) -> Result<()> {
    if let Some(Value::Object(extra)) = request.options.extra.get("extra_headers") {
        for (name, value) in extra {
            let value = value
                .as_str()
                .and_then(|value| HeaderValue::from_str(value).ok());
            let name = HeaderName::try_from(name).ok();
            let (Some(name), Some(value)) = (name, value) else {
                return Err(wrong(
                    "extra_headers has a name or a value that a header cannot have.",
                ));
            };
            headers.insert(name, value);
        }
    }
    if let Some(ExtraHeaders(extra)) = request.call.values.get() {
        headers.extend(extra.clone());
    }
    Ok(())
}

/// The open option `timeout`, in seconds.
fn timeout(options: &ChatOptions) -> Result<Option<Duration>> {
    match options.extra.get("timeout") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
            .map(Some)
            .ok_or_else(|| wrong("timeout must be a number of seconds.")),
    }
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
