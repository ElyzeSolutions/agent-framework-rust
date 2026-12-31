//! Looks at a run, and keeps tools from running.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::Content;
use agent_framework_core::{
    BoxFuture, ChatContext, Middleware, MiddlewareFuture, Next, RunEvent, RunObserver, ToolCall,
    Verdict,
};

use crate::history::input_number;

/// How far a run came. A run that did something must not start again.
#[derive(Debug, Default)]
pub(super) struct Progress {
    asked: AtomicBool,
    answered: AtomicBool,
    used_tool: AtomicBool,
    streamed: AtomicBool,
    inputs: Mutex<Inputs>,
}

/// The numbers of the input messages.
#[derive(Debug, Default)]
struct Inputs {
    /// They go out with the call that runs now.
    sent: BTreeSet<usize>,
    /// They went out with a call that the model answered. Each has the id that the conversation got at the service.
    arrived: Vec<(Option<String>, BTreeSet<usize>)>,
}

impl Progress {
    pub(super) fn has_update(&self) {
        self.streamed.store(true, Ordering::Release);
    }

    fn has_answer(&self, conversation_id: Option<&str>) {
        self.answered.store(true, Ordering::Release);
        let mut inputs = self.inputs.lock().unwrap_or_else(PoisonError::into_inner);
        let sent = std::mem::take(&mut inputs.sent);
        let id = conversation_id.map(str::to_owned);
        inputs.arrived.push((id, sent));
    }

    /// The input messages that the model got. Middleware can take one away, and then the caller must be able to send it again.
    pub(super) fn arrived(&self) -> BTreeSet<usize> {
        let inputs = self.inputs.lock().unwrap_or_else(PoisonError::into_inner);
        let arrived = inputs.arrived.iter().flat_map(|(_, sent)| sent);
        arrived.copied().collect()
    }

    /// The input messages in the conversation with this id at the service. After a failed run the next one goes on from there, so the
    /// caller must send again what an answer after it had.
    pub(super) fn arrived_until(&self, conversation_id: Option<&str>) -> BTreeSet<usize> {
        let inputs = self.inputs.lock().unwrap_or_else(PoisonError::into_inner);
        let is_last =
            |(id, _): &(Option<String>, _)| id.is_some() && id.as_deref() == conversation_id;
        let count = inputs
            .arrived
            .iter()
            .rposition(is_last)
            .map_or(0, |last| last + 1);
        let arrived = inputs.arrived.iter().take(count);
        arrived.flat_map(|(_, sent)| sent).copied().collect()
    }

    /// The run asked the model once, and nothing came back.
    pub(super) fn is_only_refused(&self) -> bool {
        let is = |flag: &AtomicBool| flag.load(Ordering::Acquire);
        is(&self.asked) && !is(&self.answered) && !is(&self.used_tool) && !is(&self.streamed)
    }
}

impl RunObserver for Progress {
    fn event<'a>(&'a self, event: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        if let RunEvent::ModelCallEnded {
            is_answered: true,
            conversation_id,
            ..
        } = event
        {
            self.has_answer(conversation_id.as_deref());
        }
        let flag = match event {
            RunEvent::ModelCallStarted { .. } => Some(&self.asked),
            RunEvent::ToolStarted { .. } => Some(&self.used_tool),
            _ => None,
        };
        if let Some(flag) = flag {
            flag.store(true, Ordering::Release);
        }
        Box::pin(std::future::ready(Verdict::Continue))
    }
}

/// Sees which input messages go to the model. It is inside of all other middleware.
#[derive(Debug)]
pub(super) struct SeenInputs(pub(super) Arc<Progress>);

impl Middleware<ChatContext> for SeenInputs {
    fn handle<'a>(
        &'a self,
        call: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        let sent = call.request.messages.visible().filter_map(input_number);
        let sent = sent.collect();
        let mut inputs = self.0.inputs.lock().unwrap_or_else(PoisonError::into_inner);
        inputs.sent = sent;
        drop(inputs);
        Box::pin(async move { next.run(call).await })
    }

    fn is_optional(&self) -> bool {
        true
    }
}

/// Answers in the place of each tool, for a caller that wants no tools.
#[derive(Debug)]
pub(super) struct NoTools;

impl Middleware<ToolCall> for NoTools {
    fn handle<'a>(
        &'a self,
        call: &'a mut ToolCall,
        _next: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        call.output = Some(vec![Content::text(
            "Tool execution is disabled for this invocation.",
        )]);
        Box::pin(std::future::ready(Ok(())))
    }
}
