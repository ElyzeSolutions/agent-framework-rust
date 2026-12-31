//! The innermost part of a model call: compaction, and then the client. It sees what all middleware made of the request.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::transcript::{CharacterEstimate, MessageList, Tokenizer};
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, ContentKind, Error, ErrorKind, Result, UsageDetails,
};
use agent_framework_core::{
    BoxFuture, CallPurpose, ChatClient as _, ChatContext, ChatOptions, ClientInfo,
    CompactionContext, CompactionStrategy, Endpoint, FinalReason, Halt, Instructions,
    MiddlewareFuture, ModelCallInfo, RunEvent, StreamWatch, ToolChoice,
};
use agent_framework_telemetry::ObservedClient;
use serde::Serialize;

use super::decisions::Decisions;
use super::identity::with_identity;
use crate::LOCAL_HISTORY_CONVERSATION;
use crate::run::Setup;

/// Sends one request. A middleware can call it again, for example for a second try.
pub(super) struct ModelEnd<'r> {
    pub(super) setup: &'r Setup,
    pub(super) last_usage: Option<&'r UsageDetails>,
    /// What compaction decided. The run takes it over.
    pub(super) decisions: Decisions,
    pub(super) was_called: AtomicBool,
    /// A request is open, and the service has not answered yet.
    pub(super) is_waiting: AtomicBool,
    /// The time of the run was over before the request of a turn was sent. So this request asks for the last answer.
    pub(super) is_late: AtomicBool,
    pub(super) answered: Answered,
}

/// The last complete answer of the service in one model call. Middleware can fail after it.
#[derive(Clone, Default)]
pub(super) struct Answered(Arc<Mutex<Option<ServiceAnswer>>>);

/// What stays known of an answer of the service.
pub(super) struct ServiceAnswer {
    pub(super) conversation_id: Option<String>,
}

impl Answered {
    pub(super) fn take(&self) -> Option<ServiceAnswer> {
        let mut answer = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        answer.take()
    }
}

impl StreamWatch<ChatResponseUpdate, ChatResponse> for Answered {
    fn end(&mut self, end: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        let answer = end.as_ref().ok().map(|response| ServiceAnswer {
            conversation_id: response.conversation_id.clone(),
        });
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = answer;
        Box::pin(std::future::ready(end))
    }
}

impl Endpoint<ChatContext> for ModelEnd<'_> {
    fn call<'a>(&'a self, context: &'a mut ChatContext) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            self.compact(context).await?;
            self.was_called.store(true, Ordering::Release);
            let mut request = context.request.clone();
            request
                .messages
                .entries_mut()
                .retain(|entry| !entry.is_excluded());
            if self.is_out_of_time(&request.call) {
                // A transport starts no request after the deadline, and then the run would end without an answer.
                self.is_late.store(true, Ordering::Release);
                request.call.purpose = CallPurpose::Final(FinalReason::Time);
                request.call.deadline = None;
                request.options.tool_choice = Some(ToolChoice::NONE);
            }
            let client = Arc::clone(&self.setup.client);
            let mut reply = if self.setup.config.observes_requests {
                // Compaction is done, so the telemetry shows what the service really gets.
                ObservedClient::new(client).respond(request)
            } else {
                client.respond(request)
            };
            if self.setup.config.is_enabled {
                reply = with_identity(reply);
            }
            if self.setup.observer.is_some() {
                reply = reply.watch(self.answered.clone());
            }
            reply.follow(&self.setup.stop);
            // A middleware can try again after a refused request, so it must hear of the refusal here.
            self.is_waiting.store(true, Ordering::Release);
            let ready = reply.ready().await;
            self.is_waiting.store(false, Ordering::Release);
            ready?;
            context.reply = Some(reply);
            Ok(())
        })
    }
}

impl ModelEnd<'_> {
    /// Middleware or compaction took the rest of the time.
    fn is_out_of_time(&self, call: &ModelCallInfo) -> bool {
        let config = &self.setup.config;
        let is_turn = config.is_enabled && call.purpose == CallPurpose::Turn;
        is_turn && call.deadline.is_some_and(|end| config.clock.now() >= end)
    }

    /// Makes the request smaller. The marks stay in the request, so a second try does not do the work again.
    async fn compact(&self, context: &mut ChatContext) -> Result<(), Halt> {
        self.decisions.take_from(&mut context.request.messages);
        let Some(strategy) = context.compaction.strategy.clone() else {
            return Ok(());
        };
        check_history(
            &*strategy,
            self.setup.client.info(),
            &context.request.options,
        )?;
        let tokenizer = context
            .compaction
            .tokenizer
            .clone()
            .or_else(|| strategy.tokenizer());
        let tokenizer = tokenizer.as_deref().unwrap_or(&CharacterEstimate);
        let mut about = CompactionContext::new(context.request.call.clone());
        about.last_usage = self.last_usage.cloned();
        about.tokenizer.clone_from(&context.compaction.tokenizer);
        about.fixed_tokens = fixed_tokens(&context.request.options, tokenizer);
        let messages = &mut context.request.messages;
        let count = |messages: &MessageList| {
            let has_observer = self.setup.observer.is_some();
            has_observer.then(|| tokens(messages, tokenizer))
        };
        let started = RunEvent::compaction_started(strategy.name());
        let verdict = self.setup.observe(started).await;
        let before = count(messages);
        if let Err(error) = verdict {
            let tokens = before.unwrap_or_default();
            let ended = RunEvent::compaction_ended(tokens, tokens);
            // The first error wins.
            let _ = self.setup.observe(ended).await;
            return Err(error.into());
        }
        self.decisions.show_to(messages);
        let result = strategy.compact_with(messages, &about).await;
        self.decisions.take_from(messages);
        let verdict = match (before, count(messages)) {
            (Some(before), Some(after)) => {
                let ended = RunEvent::compaction_ended(before, after);
                self.setup.observe(ended).await
            }
            _ => Ok(()),
        };
        // The first error wins.
        result?;
        Ok(verdict?)
    }
}

/// A strategy that changes the history makes no sense when the service keeps the history.
fn check_history(
    strategy: &dyn CompactionStrategy,
    info: &ClientInfo,
    options: &ChatOptions,
) -> Result<()> {
    if !strategy.requires_client_managed_history() {
        return Ok(());
    }
    let stores = options.store.unwrap_or(info.stores_by_default);
    let conversation = options.conversation_id.as_deref().unwrap_or_default();
    let is_continued = !conversation.is_empty() && conversation != LOCAL_HISTORY_CONVERSATION;
    let has_other = info.continuation_options.iter().any(|name| {
        let value = options.extra.get(*name);
        value.is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
    });
    if stores || is_continued || has_other {
        let text = "Agent-triggered compaction requires client-managed history. Set store=False and do not use a service-managed continuation option.";
        return Err(Error::new(ErrorKind::ChatClientInvalidRequest, text));
    }
    Ok(())
}

/// About how many tokens the instructions and the tools have.
fn fixed_tokens(options: &ChatOptions, tokenizer: &dyn Tokenizer) -> u64 {
    let instructions = match &options.instructions {
        Some(Instructions::Text(text)) => tokenizer.count(text),
        Some(Instructions::Parts(parts)) => json_tokens(parts, tokenizer),
        None => 0,
    };
    let tools = options.tools.iter().map(|tool| {
        let spec = tool.spec();
        let texts = tokenizer.count(&spec.name) + tokenizer.count(&spec.description);
        texts + json_tokens(&*spec.parameters, tokenizer)
    });
    instructions + tools.sum::<u64>()
}

fn json_tokens(value: &impl Serialize, tokenizer: &dyn Tokenizer) -> u64 {
    serde_json::to_string(value).map_or(0, |text| tokenizer.count(&text))
}

/// About how many tokens the visible messages have.
fn tokens(messages: &MessageList, tokenizer: &dyn Tokenizer) -> u64 {
    let contents = messages.visible().flat_map(|message| &message.contents);
    contents.map(|content| count(content, tokenizer)).sum()
}

fn count(content: &Content, tokenizer: &dyn Tokenizer) -> u64 {
    match &content.kind {
        ContentKind::Text(text) => tokenizer.count(&text.text),
        ContentKind::FunctionResult(result) => tokenizer.count(result.text()),
        _ => json_tokens(content, tokenizer),
    }
}
