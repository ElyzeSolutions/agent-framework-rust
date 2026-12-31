//! One call: from the request to the end of the answer.
//!
//! The service pauses an answer that takes long (`pause_turn`). Then the client sends the answer back, and the service goes on. The
//! caller sees one answer.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{ChatResponse, FinishReason, Result, UsageDetails};
use agent_framework_core::{ChatOptions, ChatRequest, ChatStream, Delivery};
use agent_framework_transport::{CallInfo, HeaderNames, TransportRequest, TransportResponse};
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;

use super::{Inner, wire};
use crate::request::{RequestBody, shell_name, wrong};
use crate::response::{AnswerContext, no_answer, read_body, read_turn, service_error};

const LONGEST_BODY: usize = 256 * 1024 * 1024;
const LONGEST_ERROR: usize = 1024 * 1024;
const PAUSED: &str = "pause_turn";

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

/// One call with all its requests.
struct Call {
    client: Arc<Inner>,
    body: RequestBody,
    /// Headers of this one call.
    headers: HeaderMap,
    /// Parameters of the address, ready to use.
    query: String,
    info: CallInfo,
    context: AnswerContext,
}

impl Inner {
    /// Sends the request and waits for the head of the answer.
    pub(super) async fn open(self: Arc<Self>, request: ChatRequest) -> Result<ChatStream> {
        let mut left = self.most_pauses;
        let mut call = self.call(&request)?;
        mark_feature_used(features::ANTHROPIC);
        let answer = call.send().await?;
        if call.info.streamed {
            return Ok(ChatStream::generate(move |out| async move {
                let mut call = call;
                let mut answer = answer;
                let mut all = Answers::default();
                loop {
                    let context = call.context(&answer);
                    let turn = read_turn(answer.body, context, &out).await?;
                    let goes_on = left > 0 && call.take_paused(&turn.response, turn.has_loss);
                    all.add(turn.response);
                    if !goes_on {
                        return Ok(all.finish());
                    }
                    left -= 1;
                    answer = call.send().await?;
                }
            }));
        }
        let mut answer = answer;
        let mut all = Answers::default();
        loop {
            let context = call.context(&answer);
            let body = answer.body.read(LONGEST_BODY).await.map_err(no_answer)?;
            let response = read_body(&body, &context)?;
            let goes_on = left > 0 && call.take_paused(&response, false);
            all.add(response);
            if !goes_on {
                return Ok(ChatStream::from_response(all.finish()));
            }
            left -= 1;
            answer = call.send().await?;
        }
    }

    fn call(self: Arc<Self>, request: &ChatRequest) -> Result<Call> {
        let options = &request.options;
        let body = self.prepare(request)?;
        let mut info = CallInfo::default();
        info.model = body.model().map(Into::into);
        info.streamed = request.delivery == Delivery::Streamed;
        info.run_id = Some(Arc::clone(&request.call.run_id)).filter(|id| !id.is_empty());
        info.call_index = Some(request.call.index).filter(|index| *index > 0);
        info.deadline = request.call.deadline;
        info.idle_timeout = timeout(options)?.or(self.idle_timeout);
        info.context = request.call.values.typed().clone();
        let context = AnswerContext {
            local_shell: shell_name(&options.tools).map(str::to_owned),
            framing: self.route.framing(),
            ..AnswerContext::default()
        };
        Ok(Call {
            headers: extra_headers(request)?,
            query: extra_query(options)?,
            client: self,
            body,
            info,
            context,
        })
    }
}

impl Call {
    async fn send(&self) -> Result<TransportResponse> {
        let client = &self.client;
        let version = &client.service.api_version;
        let mut written = client
            .route
            .write(&self.body, self.info.streamed, version)?;
        if !self.query.is_empty() {
            let mark = if written.path.contains('?') { '&' } else { '?' };
            written.path.push(mark);
            written.path.push_str(&self.query);
        }
        let mut request = TransportRequest::new(Method::POST, written.path, written.body);
        request.headers = written.headers;
        let json = HeaderValue::from_static("application/json");
        request.headers.insert(CONTENT_TYPE, json);
        let accept = match (self.info.streamed, self.context.framing) {
            (false, _) => "application/json",
            (true, crate::response::Framing::AwsEventStream) => {
                "application/vnd.amazon.eventstream"
            }
            (true, _) => "text/event-stream",
        };
        request
            .headers
            .insert(ACCEPT, HeaderValue::from_static(accept));
        request.headers.extend(self.headers.clone());
        request.call = self.info.clone();
        let answer = client.transport.send(request).await.map_err(no_answer)?;
        if answer.status.is_success() {
            return Ok(answer);
        }
        // The status says enough when the body breaks.
        let body = answer.body.read(LONGEST_ERROR).await.unwrap_or_default();
        Err(service_error(answer.status, &answer.headers, &body))
    }

    /// What the parser must know about this answer. A gateway can send server-sent events also for Amazon.
    fn context(&self, answer: &TransportResponse) -> AnswerContext {
        let mut context = self.context.clone();
        context.headers = answer.headers.clone();
        let kind = answer.headers.get(CONTENT_TYPE);
        let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
        if kind.starts_with("text/event-stream") {
            context.framing = crate::response::Framing::ServerSentEvents;
        }
        context
    }

    /// Puts a paused answer into the next request. `false`: the answer is not paused, or the service could not go on with it.
    fn take_paused(&mut self, response: &ChatResponse, has_loss: bool) -> bool {
        let reason = response.finish_reason.as_ref().map(FinishReason::as_str);
        reason == Some(PAUSED) && self.body.go_on(&response.messages, has_loss)
    }
}

/// The answers of all requests of one call as one answer.
#[derive(Default)]
struct Answers(Option<ChatResponse>);

impl Answers {
    /// Each part keeps its messages. The last one says how the answer ended.
    fn add(&mut self, later: ChatResponse) {
        let Some(mut all) = self.0.take() else {
            self.0 = Some(later);
            return;
        };
        all.messages.extend(later.messages);
        all.raw.append(later.raw);
        let usage = match (all.usage_details, later.usage_details) {
            (Some(mut all), Some(later)) => {
                all += &later;
                Some(all)
            }
            (all, later) => all.or(later),
        };
        self.0 = Some(ChatResponse {
            messages: all.messages,
            raw: all.raw,
            usage_details: usage.filter(|usage: &UsageDetails| !usage.is_empty()),
            ..later
        });
    }

    fn finish(self) -> ChatResponse {
        self.0.unwrap_or_default()
    }
}

/// The open option `extra_query`: more parameters of the address, for example for a gateway.
fn extra_query(options: &ChatOptions) -> Result<String> {
    let refused = || wrong("extra_query must be a mapping with texts, numbers or booleans.");
    let fields = match options.extra.get("extra_query") {
        None | Some(Value::Null) => return Ok(String::new()),
        Some(Value::Object(fields)) => fields,
        Some(_) => return Err(refused()),
    };
    let fields = fields.iter().filter(|(_, value)| !value.is_null());
    let mut query = fields
        .map(|(name, value)| {
            let value = match value {
                Value::String(text) => wire::encoded(text),
                Value::Number(_) | Value::Bool(_) => wire::encoded(&value.to_string()),
                _ => return Err(refused()),
            };
            Ok(format!("{}={value}", wire::encoded(name)))
        })
        .collect::<Result<Vec<_>>>()?;
    query.sort_unstable();
    Ok(query.join("&"))
}

/// Headers of this one call: in the open options, or in its values.
fn extra_headers(request: &ChatRequest) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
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
    Ok(headers)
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
