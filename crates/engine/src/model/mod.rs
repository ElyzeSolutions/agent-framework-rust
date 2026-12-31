//! One model call: from the state of the run to one complete answer, with live updates on the way.

mod clean;
mod decisions;
mod end;
mod identity;
mod options;
mod progress;
mod read;

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::Poll;

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{ChatResponse, ErrorKind, Result};
use agent_framework_core::{
    CallPurpose, ChatContext, ChatOptions, ChatRequest, ChatStream, Delivery, ModelCallInfo,
    RunEvent, RunObserver, ToolChoice,
};

use crate::chain::run_middleware;
use crate::contents::{id_of, open_calls};
use crate::drive::Out;
use crate::run::{Run, stopped};
use decisions::Decisions;
use end::{Answered, ModelEnd};
use identity::with_identity;
use progress::{Progress, Tries};

/// A complete answer of the service.
pub(crate) struct Answer {
    pub(crate) response: ChatResponse,
    pub(crate) ended: Ended,
}

/// The end of a call that the service accepted. The run takes the answer over first and gives this to [`Run::end_call`] then. So an
/// error here never sends anything to the service a second time.
pub(crate) struct Ended {
    event: RunEvent,
    /// Whether the run could keep what middleware changed in the options.
    changes: Result<()>,
}

/// One request of the run.
pub(crate) struct Ask<'a> {
    pub(crate) purpose: CallPurpose,
    pub(crate) messages: MessageList,
    pub(crate) options: ChatOptions,
    pub(crate) delivery: Delivery,
    /// Where the updates go. `None`: nobody reads them.
    pub(crate) out: Option<&'a Out>,
}

impl Run {
    /// Asks the model for the next step of the conversation. When it fails, the results that no answer has carried go to the service
    /// or into the session.
    pub(crate) async fn ask(&mut self, purpose: CallPurpose, out: &Out) -> Result<ChatResponse> {
        let mut options = self.options.clone();
        options.tools = self.tools.snapshot();
        if purpose != CallPurpose::Turn {
            options.tool_choice = Some(ToolChoice::NONE);
        }
        let ask = Ask {
            purpose,
            messages: self.conversation.for_call(),
            options,
            delivery: self.setup.delivery,
            out: self.setup.has_updates().then_some(out),
        };
        let before = self.service_state();
        match self.call_model(ask).await {
            Ok(Answer { response, ended }) => {
                self.fresh_results.clear();
                let cleared = self.clear_record();
                self.follow_service(&response);
                self.follow_late(before, &response);
                let kept = cleared.and_then(|()| self.keep_unstarted(&response));
                let verdict = self.end_call(ended).await;
                match kept.and(verdict) {
                    Ok(()) => Ok(response),
                    Err(error) => {
                        self.end_unstarted(response);
                        Err(error)
                    }
                }
            }
            Err(error) if error.kind() == ErrorKind::ResponseInvalidated => {
                // The answer never happened. So the session goes back to the state before this request.
                self.forget_budget();
                self.go_back(before);
                Err(error)
            }
            Err(error) if self.keep_accepted(&error) => Err(error),
            Err(error) => {
                if error.kind() != ErrorKind::Cancelled && !self.setup.stop.is_stopped() {
                    self.settle_after_failure().await;
                }
                Err(error)
            }
        }
    }

    /// Asks the model one time, without the loop.
    pub(crate) async fn ask_once(&mut self, out: &Out) -> Result<ChatResponse> {
        let mut options = self.options.clone();
        options.tools = self.tools.snapshot();
        let ask = Ask {
            purpose: CallPurpose::Turn,
            messages: self.conversation.for_call(),
            options,
            delivery: self.setup.delivery,
            out: self.setup.has_updates().then_some(out),
        };
        let Answer { response, ended } = self.call_model(ask).await?;
        self.follow_service(&response);
        let verdict = self.end_call(ended).await;
        verdict.map(|()| response)
    }

    /// Tells the observer the end of a call. The error is of the observer, or of a change that middleware made.
    pub(crate) async fn end_call(&self, ended: Ended) -> Result<()> {
        let verdict = self.setup.observe(ended.event).await;
        ended.changes.and(verdict)
    }

    /// Sends one request through the complete chain and reads its answer. The observer gets one start and one end, for each way it
    /// can end. The caller must give the end that comes with an answer to [`Run::end_call`].
    pub(crate) async fn call_model(&mut self, ask: Ask<'_>) -> Result<Answer> {
        self.setup.check_stop()?;
        self.calls += 1;
        let (index, purpose) = (self.calls, ask.purpose);
        let event = RunEvent::model_call_started(index, purpose);
        let verdict = self.setup.observe(event).await;
        let mut progress = Progress::start(Arc::clone(&self.setup.config.clock));
        if let Err(error) = verdict {
            // The first error wins.
            let _ = self.setup.observe(progress.end(index, 0)).await;
            return Err(error);
        }
        let tries = self.setup.observer.clone().map(Tries::new);
        let answered = Answered::default();
        let sent = self.send_and_read(ask, tries.clone(), answered.clone(), &mut progress);
        // On the heap, so the state of a run that waits for a tool stays small.
        let result = Box::pin(sent).await;
        let tries = tries.map_or(1, |tries| tries.count());
        let mut event = progress.end(index, tries);
        let (response, changes) = match result {
            Ok(done) => done,
            Err(error) => {
                if let RunEvent::ModelCallEnded {
                    is_answered,
                    conversation_id,
                    ..
                } = &mut event
                    && let Some(answer) = answered.take()
                {
                    *is_answered = true;
                    *conversation_id = answer.conversation_id;
                }
                // The first error wins.
                let _ = self.setup.observe(event).await;
                self.open_text = progress.into_text();
                return Err(error);
            }
        };
        if let RunEvent::ModelCallEnded {
            is_answered,
            conversation_id,
            finish_reason,
            usage,
            calls,
            ..
        } = &mut event
        {
            *is_answered = true;
            conversation_id.clone_from(&response.conversation_id);
            finish_reason.clone_from(&response.finish_reason);
            usage.clone_from(&response.usage_details);
            let is_turn = self.purpose_now(purpose) == CallPurpose::Turn;
            let is_run = self.setup.config.is_enabled && is_turn;
            if is_run {
                let open = open_calls(&response.messages);
                calls.extend(open.iter().filter_map(id_of).map(str::to_owned));
            }
        }
        if response.usage_details.is_some() {
            self.last_usage.clone_from(&response.usage_details);
        }
        let ended = Ended { event, changes };
        Ok(Answer { response, ended })
    }

    /// The answer, and whether the run could keep the changes of the options.
    async fn send_and_read(
        &mut self,
        ask: Ask<'_>,
        tries: Option<Arc<Tries>>,
        answered: Answered,
        progress: &mut Progress,
    ) -> Result<(ChatResponse, Result<()>)> {
        let mut values = self.setup.values.clone();
        if let Some(tries) = tries {
            // The client tells this observer when it waits for its next try.
            values = values.with::<Arc<dyn RunObserver>>(tries);
        }
        let request = ChatRequest {
            messages: ask.messages,
            options: ask.options,
            delivery: ask.delivery,
            call: ModelCallInfo {
                run_id: Arc::clone(&self.setup.id),
                index: self.calls,
                purpose: ask.purpose,
                // A limit never stops the answer that ends the run, and the time of this one can be over.
                deadline: self.deadline().filter(|_| ask.purpose == CallPurpose::Turn),
                values,
                stop: self.setup.stop.clone(),
            },
        };
        let mut context = ChatContext::new(request);
        context.compaction = self.setup.compaction.clone();
        context.session = self.setup.session().cloned();
        context.control = self.setup.control.clone();
        let given = context.request.options.clone();
        let reply = self.run_chain(&mut context, answered).await;
        // Also after an error: a settlement can come next.
        let now = std::mem::take(&mut context.request.options);
        let changes = options::keep_changes(&mut self.options, &self.tools, given, now);
        let purpose = self.purpose_now(ask.purpose);
        let read = self.read(reply?, purpose, ask.out, progress);
        Ok((read.await?, changes))
    }

    /// Runs the chat middleware and opens the request. It ends when the service accepted or refused the request. A stop ends the
    /// work of the middleware at once.
    async fn run_chain(
        &mut self,
        context: &mut ChatContext,
        answered: Answered,
    ) -> Result<ChatStream> {
        let decisions = Decisions::default();
        let chain = decisions.around(&self.setup.chat_middleware);
        let end = ModelEnd {
            setup: &self.setup,
            last_usage: self.last_usage.as_ref(),
            decisions: decisions.clone(),
            was_called: false.into(),
            is_waiting: false.into(),
            is_late: false.into(),
            answered,
        };
        let reply = {
            let mut chain = pin!(run_middleware(&chain, &end, context));
            let mut stop = pin!(self.setup.stop.stopped());
            let mut reason = None;
            std::future::poll_fn(|task| {
                if let Poll::Ready(reply) = chain.as_mut().poll(task) {
                    return Poll::Ready(reply);
                }
                if reason.is_none()
                    && let Poll::Ready(new) = stop.as_mut().poll(task)
                {
                    reason = Some(new);
                }
                match &reason {
                    // An open request hears of the stop too, and ends in order.
                    Some(reason) if !end.is_waiting.load(Ordering::Acquire) => {
                        Poll::Ready(Err(stopped(reason)))
                    }
                    _ => Poll::Pending,
                }
            })
            .await
        };
        let was_called = end.was_called.into_inner();
        if end.is_late.into_inner() {
            self.end_time();
        }
        // The decisions of compaction hold also when the request failed.
        self.conversation.apply(decisions.take());
        let reply = reply?.unwrap_or_else(|| {
            // A middleware may end the call without an answer. Then the answer is empty.
            ChatStream::from_response(ChatResponse::default())
        });
        if was_called || !self.setup.config.is_enabled {
            return Ok(reply);
        }
        Ok(with_identity(reply))
    }
}
