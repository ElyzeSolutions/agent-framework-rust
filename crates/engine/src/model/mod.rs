//! One model call: from the state of the run to one complete answer, with live updates on the way.

mod clean;
mod end;
mod identity;
mod progress;
mod read;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{ChatResponse, ErrorKind, Result};
use agent_framework_core::{
    CallPurpose, ChatContext, ChatOptions, ChatRequest, ChatStream, Delivery, Halt, ModelCallInfo,
    Next, RunEvent, RunObserver, Session, ToolChoice,
};

use crate::contents::{id_of, open_calls};
use crate::drive::Out;
use crate::run::{Run, stopped};
use end::ModelEnd;
use identity::with_identity;
use progress::{Progress, Tries};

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
        let service_id = self.setup.session().map(Session::service_id);
        match self.call_model(ask).await {
            Ok(response) => {
                self.fresh_results.clear();
                self.clear_record()?;
                self.follow_service(&response);
                Ok(response)
            }
            Err(error) if error.kind() == ErrorKind::ResponseInvalidated => {
                // The answer never happened. So the session goes back to the state before this request.
                self.forget_budget();
                if let (Some(session), Some(id)) = (self.setup.session(), service_id) {
                    session.set_service_id(id);
                }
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
        self.call_model(ask).await
    }

    /// Sends one request through the complete chain and reads its answer. The observer gets one start and one end, for each way it
    /// can end.
    pub(crate) async fn call_model(&mut self, ask: Ask<'_>) -> Result<ChatResponse> {
        self.setup.check_stop()?;
        self.calls += 1;
        let (index, purpose) = (self.calls, ask.purpose);
        let event = RunEvent::model_call_started(index, purpose);
        self.setup.observe(event).await?;
        let mut progress = Progress::start(Arc::clone(&self.setup.config.clock));
        let tries = self.setup.observer.clone().map(Tries::new);
        let result = self.send_and_read(ask, tries.clone(), &mut progress).await;
        let tries = tries.map_or(1, |tries| tries.count());
        let mut end = progress.end(index, tries);
        if let (
            Ok(response),
            RunEvent::ModelCallEnded {
                finish_reason,
                usage,
                calls,
                ..
            },
        ) = (&result, &mut end)
        {
            finish_reason.clone_from(&response.finish_reason);
            usage.clone_from(&response.usage_details);
            let is_run = self.setup.config.is_enabled && purpose == CallPurpose::Turn;
            if is_run {
                let open = open_calls(&response.messages);
                calls.extend(open.iter().filter_map(id_of).map(str::to_owned));
            }
        }
        let verdict = self.setup.observe(end).await;
        // The first error wins.
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                self.open_text = progress.into_text();
                return Err(error);
            }
        };
        if response.usage_details.is_some() {
            self.last_usage.clone_from(&response.usage_details);
        }
        verdict.map(|()| response)
    }

    async fn send_and_read(
        &mut self,
        ask: Ask<'_>,
        tries: Option<Arc<Tries>>,
        progress: &mut Progress,
    ) -> Result<ChatResponse> {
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
                deadline: self.deadline(),
                values,
                stop: self.setup.stop.clone(),
            },
        };
        let mut context = ChatContext::new(request);
        context.compaction = self.setup.compaction.clone();
        context.session = self.setup.session().cloned();
        context.control = self.setup.control.clone();
        let reply = self.run_chain(&mut context).await?;
        self.read(reply, ask.purpose, ask.out, progress).await
    }

    /// Runs the chat middleware and opens the request. It ends when the service accepted or refused the request. A stop ends the
    /// work of the middleware at once.
    async fn run_chain(&mut self, context: &mut ChatContext) -> Result<ChatStream> {
        let end = ModelEnd {
            setup: &self.setup,
            last_usage: self.last_usage.as_ref(),
            changes: Mutex::default(),
            was_called: false.into(),
            is_waiting: false.into(),
        };
        let next = Next::new(&self.setup.chat_middleware, &end);
        let halt = {
            let mut chain = next.run(context);
            let mut stop = std::pin::pin!(self.setup.stop.stopped());
            let mut reason = None;
            std::future::poll_fn(|task| {
                if let Poll::Ready(halt) = chain.as_mut().poll(task) {
                    return Poll::Ready(halt);
                }
                if reason.is_none()
                    && let Poll::Ready(new) = stop.as_mut().poll(task)
                {
                    reason = Some(new);
                }
                match &reason {
                    // An open request hears of the stop too, and ends in order.
                    Some(reason) if !end.is_waiting.load(Ordering::Acquire) => {
                        Poll::Ready(Err(Halt::Fail(stopped(reason))))
                    }
                    _ => Poll::Pending,
                }
            })
            .await
        };
        let was_called = end.was_called.into_inner();
        let changes = end
            .changes
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        // The decisions of compaction hold also when the request failed.
        self.conversation.apply(changes);
        if let Err(Halt::Fail(error)) = halt {
            return Err(error);
        }
        let reply = context.reply.take().unwrap_or_else(|| {
            // A middleware may end the call without an answer. Then the answer is empty.
            ChatStream::from_response(ChatResponse::default())
        });
        if was_called || !self.setup.config.is_enabled {
            return Ok(reply);
        }
        Ok(with_identity(reply))
    }
}
