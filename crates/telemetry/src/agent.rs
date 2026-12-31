//! The span of a run of an agent.

use agent_framework_core::telemetry::{Conventions, Telemetry, error_name, names};
use agent_framework_core::types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{AgentInfo, AgentStream, ChatOptions, StopReason, StopToken, Values};
use futures_util::StreamExt as _;
use serde_json::json;
use tracing::field::Empty;
use tracing::{Instrument as _, Span};

use crate::operation::provider_key;
use crate::record::{RunRecord, TelemetryConversation};
use crate::{content, settings, tools, usage};

/// The name of the provider of an agent that has no other one.
pub const AGENT_PROVIDER: &str = "microsoft.agent_framework";

/// What is known before a run.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RunFacts<'a> {
    /// Who runs.
    pub agent: &'a AgentInfo,
    /// The name of the provider. The default is [`AGENT_PROVIDER`].
    pub provider: &'a str,
    /// The options of the agent and of the run together.
    pub options: ChatOptions,
    /// The id of the conversation at the service.
    pub conversation: Option<String>,
    /// The new messages of the caller.
    pub input: &'a [Message],
    /// Stops the run.
    pub stop: StopToken,
}

impl<'a> RunFacts<'a> {
    /// Facts about a run of this agent.
    #[must_use]
    pub fn new(agent: &'a AgentInfo, input: &'a [Message]) -> Self {
        Self {
            agent,
            provider: AGENT_PROVIDER,
            options: ChatOptions::default(),
            conversation: None,
            input,
            stop: StopToken::new(),
        }
    }
}

/// The span `invoke_agent {name}` of one run. A kind of agent opens it for its own runs; [`ChatAgent`] of the crate `agent` does it.
///
/// The requests and the tools of the run are inside of the span, and it adds up the tokens of the requests. When the telemetry is
/// off, it does nothing. A run that is dropped ends its span too.
///
/// [`ChatAgent`]: https://docs.rs/agent-framework-rust-agent
#[must_use = "the span ends when this value is dropped"]
pub struct RunSpan(Option<RunCall>);

impl RunSpan {
    /// Opens the span, inside of the span that is active now. The values of the run get what the requests need to find it.
    ///
    /// `facts` is only called when the telemetry is on.
    pub fn open<'a>(values: &mut Values, facts: impl FnOnce() -> RunFacts<'a>) -> Self {
        let telemetry = Telemetry::of(values);
        if !telemetry.is_on() {
            return Self(None);
        }
        let telemetry = telemetry.clone();
        let call = RunCall::start(telemetry, values, facts());
        let old = std::mem::take(values);
        *values = old.with(call.record.clone());
        Self(Some(call))
    }

    /// Does work before the answer in the span, for example the work of context providers.
    ///
    /// # Errors
    ///
    /// The error of the work. It is also on the span.
    pub async fn prepare<T>(&mut self, work: impl Future<Output = Result<T>>) -> Result<T> {
        let Some(call) = &mut self.0 else {
            return work.await;
        };
        let result = work.instrument(call.span.clone()).await;
        if let Err(error) = &result {
            call.failed(error);
        }
        result
    }

    /// Puts the answer into the span. The span ends together with the stream.
    ///
    /// The span is active only while the stream works, not between two reads.
    pub fn around(self, stream: impl FnOnce() -> AgentStream) -> AgentStream {
        let Some(mut call) = self.0 else {
            return stream();
        };
        let span = call.span.clone();
        let inner = span.in_scope(stream);
        let stop = StopToken::new();
        let outer = stop.clone();
        AgentStream::generate_with(stop, |out| async move {
            // The call is older than the stream, so it is dropped later and its span ends last.
            call.is_read = true;
            let mut inner = inner.scope(move || span.clone().entered());
            inner.follow(&outer);
            while let Some(update) = inner.next().await {
                // The error comes again at the end.
                let Ok(update) = update else { break };
                call.update(&update);
                out.send(update).await;
            }
            let end = inner.finish().await;
            call.end(&end);
            end
        })
    }
}

/// Tells about one run. When it is dropped before its end, the parts so far count.
struct RunCall {
    span: Span,
    telemetry: Telemetry,
    record: RunRecord,
    stop: StopToken,
    /// Somebody may see the messages, and somebody reads them.
    has_content: bool,
    is_read: bool,
    /// The parts so far. `None` after the end.
    parts: Option<AgentResponseJoiner>,
}

impl RunCall {
    fn start(telemetry: Telemetry, values: &Values, facts: RunFacts<'_>) -> Self {
        let RunFacts {
            agent,
            provider,
            options,
            conversation,
            input,
            stop,
        } = facts;
        let name = agent.name.as_deref().filter(|name| !name.is_empty());
        let name = name.unwrap_or(&agent.id);
        // Safe in a span: `description` is a text of the program about its agent.
        let span = tracing::info_span!(
            "invoke_agent",
            otel.name = format_args!("invoke_agent {name}"),
            otel.kind = "internal",
            otel.status_code = Empty,
            otel.status_description = Empty,
            gen_ai.operation.name = names::operation::INVOKE_AGENT,
            gen_ai.provider.name = Empty,
            gen_ai.system = Empty,
            gen_ai.agent.id = &*agent.id,
            gen_ai.agent.name = name,
            gen_ai.agent.description = agent.description.as_deref(),
            gen_ai.conversation.id = Empty,
            gen_ai.tool.definitions = Empty,
            gen_ai.request.choice.count = 1,
            gen_ai.request.model = options.model.as_deref(),
            gen_ai.request.seed = Empty,
            gen_ai.request.temperature = Empty,
            gen_ai.request.top_p = Empty,
            gen_ai.request.top_k = Empty,
            gen_ai.request.max_tokens = Empty,
            gen_ai.request.stop_sequences = Empty,
            gen_ai.request.frequency_penalty = Empty,
            gen_ai.request.presence_penalty = Empty,
            gen_ai.input.messages = Empty,
            gen_ai.system_instructions = Empty,
            gen_ai.output.messages = Empty,
            gen_ai.response.id = Empty,
            gen_ai.response.model = Empty,
            gen_ai.response.finish_reasons = Empty,
            gen_ai.usage.input_tokens = Empty,
            gen_ai.usage.output_tokens = Empty,
            gen_ai.usage.cache_creation.input_tokens = Empty,
            gen_ai.usage.cache_read.input_tokens = Empty,
            gen_ai.usage.reasoning.output_tokens = Empty,
            error.type = Empty,
        );
        span.record(provider_key(&telemetry), provider);
        settings::write(&span, &options);
        let own = values.get::<TelemetryConversation>();
        let conversation = own
            .map(TelemetryConversation::as_str)
            .or(conversation.as_deref())
            .or(options.conversation_id.as_deref());
        if let Some(conversation) = conversation {
            // Safe in a span: `conversation` is an id.
            span.record(names::CONVERSATION_ID, conversation);
        }
        let is_seen = telemetry.sink().is_recording(&span);
        if is_seen
            && telemetry.conventions() == Conventions::Latest
            && let Some(definitions) = tools::definitions(&options.tools)
        {
            // Safe in a span: `definitions` are texts of the program, without settings that can hold a secret.
            span.record(names::TOOL_DEFINITIONS, definitions);
        }
        let record = RunRecord::new(span.clone());
        // The baseline has no such attributes, and a run sends no events: the ones of its requests are enough.
        let has_content = telemetry.shows_content() && !input.is_empty() && is_seen;
        if has_content {
            // Safe in a span: `messages` is here only when the switch for private data is on.
            span.record(names::INPUT_MESSAGES, content::messages(input, None));
            let texts = content::instruction_texts(options.instructions.as_ref());
            record.set_instructions(&texts, span.id().as_ref());
        }
        Self {
            span,
            telemetry,
            record,
            stop,
            has_content,
            is_read: false,
            parts: Some(AgentResponseJoiner::new()),
        }
    }

    fn update(&mut self, update: &AgentResponseUpdate) {
        let Some(parts) = &mut self.parts else {
            return;
        };
        let mut known = AgentResponseUpdate {
            role: update.role.clone(),
            message_id: update.message_id.clone(),
            merge_mode: update.merge_mode,
            response_id: update.response_id.clone(),
            model: update.model.clone(),
            finish_reason: update.finish_reason.clone(),
            ..Default::default()
        };
        if self.has_content {
            known.contents.clone_from(&update.contents);
        }
        // Parts that do not join end the run with an error of its own.
        let _ = parts.push(known);
    }

    fn end(&mut self, end: &Result<AgentResponse>) {
        let error = match end {
            Ok(response) => {
                self.parts = None;
                self.answered(response);
                return;
            }
            Err(error) => error,
        };
        let stopped = (error.kind() == ErrorKind::Cancelled)
            .then(|| error.detail::<StopReason>())
            .flatten();
        match stopped {
            // The reader closed the stream. The drop tells about the parts so far.
            Some(reason) if reason.is_closed() => {}
            Some(reason) => self.failed(reason.error().unwrap_or(error)),
            None => self.failed(error),
        }
    }

    fn failed(&mut self, error: &Error) {
        self.parts = None;
        let name = error_name(error);
        self.telemetry.fail(&self.span, &name, &error.to_string());
    }

    fn answered(&self, response: &AgentResponse) {
        // Each request has the id of its answer. Only a run without a request to a model writes it here.
        if let Some(id) = &response.response_id
            && !self.record.has_response_id()
        {
            self.span.record(names::RESPONSE_ID, id.as_str());
        }
        if let Some(model) = &response.model {
            self.span.record(names::RESPONSE_MODEL, model.as_str());
        }
        if let Some(reason) = &response.finish_reason {
            let reasons = json!([reason.as_str()]).to_string();
            // Safe in a span: `reasons` are words of the protocol.
            self.span.record(names::FINISH_REASONS, reasons);
        }
        let usage = self.record.usage();
        if let Some(usage) = usage.as_ref().or(response.usage_details.as_ref()) {
            usage::write(&self.span, usage, self.telemetry.conventions());
        }
        if self.has_content && !response.messages.is_empty() {
            let messages = content::messages(&response.messages, None);
            // Safe in a span: `messages` is here only when the switch for private data is on.
            self.span.record(names::OUTPUT_MESSAGES, messages);
        }
    }
}

impl Drop for RunCall {
    fn drop(&mut self) {
        self.tell_parts();
        self.record.close();
    }
}

impl RunCall {
    /// Tells about a run that did not come to its end.
    fn tell_parts(&mut self) {
        let Some(parts) = self.parts.take() else {
            return;
        };
        if let Some(reason) = self.stop.reason().filter(|reason| !reason.is_closed()) {
            self.failed(&stopped(&reason));
        } else if self.is_read
            && let Ok(response) = parts.finish()
        {
            self.answered(&response);
        }
    }
}

/// The error of work that somebody stopped, and that ended without a word.
pub(crate) fn stopped(reason: &StopReason) -> Error {
    reason.error().cloned().unwrap_or_else(|| {
        let text = format!("The work was stopped: {}.", reason.as_str());
        Error::new(ErrorKind::Cancelled, text)
    })
}
