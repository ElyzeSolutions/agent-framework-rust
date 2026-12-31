//! One call: from the request to the end of the answer.
//!
//! The service pauses an answer that takes long (`pause_turn`). Then the client sends the answer back, and the service goes on. The
//! caller sees one answer.

use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{ChatResponse, FinishReason, Result, UsageDetails};
use agent_framework_core::{ChatRequest, ChatStream, Delivery};
use agent_framework_transport::{
    CallInfo, CallOptions, ExtraHeaders, TransportRequest, TransportResponse, encoded,
};
use http::Method;
use http::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderValue};

use super::Inner;
use crate::request::{RequestBody, has_tool, shell_name, wrong};
use crate::response::{AnswerContext, CODE_TOOL, no_answer, read_body, read_turn, service_error};

const LONGEST_BODY: usize = 256 * 1024 * 1024;
const LONGEST_ERROR: usize = 1024 * 1024;
const PAUSED: &str = "pause_turn";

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
        let mut extra = CallOptions::read(&options.extra).map_err(wrong)?;
        info.idle_timeout = extra.timeout.or(self.idle_timeout);
        info.context = request.call.values.typed().clone();
        let context = AnswerContext {
            local_shell: shell_name(&options.tools).map(str::to_owned),
            has_code_tool: has_tool(&options.tools, CODE_TOOL),
            framing: self.route.framing(),
            ..AnswerContext::default()
        };
        if let Some(ExtraHeaders(own)) = request.call.values.get() {
            extra.headers.extend(own.clone());
        }
        Ok(Call {
            headers: extra.headers,
            query: query(&extra.query),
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

/// Parameters of the address, ready to use.
fn query(all: &[(String, String)]) -> String {
    let one = |(name, value): &(String, String)| format!("{}={}", encoded(name), encoded(value));
    all.iter().map(one).collect::<Vec<_>>().join("&")
}
