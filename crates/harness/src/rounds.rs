//! Runs an agent several times inside of one stream.
//!
//! The reader sees one run: live updates, one sum of the tokens, and one final answer.

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, CumulativeUsageProjector, Error, ErrorKind, Message,
    Result, merge_properties,
};
use agent_framework_core::{
    AgentContext, AgentInfo, AgentStream, DetachedNext, Emitter, Halt, Next, RunRequest, StopToken,
    Tool, Values,
};
use agent_framework_engine::run_until_stopped;

/// The rest of the chain, and what each round gets.
pub(crate) struct Rounds {
    agent: AgentInfo,
    /// The tools of the agent, for the middleware inside.
    tools: Vec<Tool>,
    metadata: Values,
    next: DetachedNext<AgentContext>,
    /// Stops this stream. It is not the token of the caller, because a reader that closes the stream must not stop other work.
    stop: StopToken,
    /// What a round gets. Each round sets its own input.
    pub(crate) request: RunRequest,
    out: Emitter<AgentResponseUpdate>,
    usage: CumulativeUsageProjector,
}

/// One round that has started.
pub(crate) struct Opened {
    /// The answer. `None`: a middleware ended the round without one.
    pub(crate) reply: Option<AgentStream>,
    /// A middleware inside ended the run on purpose. There must be no other round.
    pub(crate) is_ended: bool,
}

impl Rounds {
    /// Puts the stream of `run` into the context. The first part of the work happens here, so a middleware outside hears of a refused
    /// request.
    pub(crate) async fn start<F, B>(
        context: &mut AgentContext,
        next: &Next<'_, AgentContext>,
        run: F,
    ) -> Result<(), Halt>
    where
        F: FnOnce(Self) -> B + Send + 'static,
        B: Future<Output = Result<AgentResponse>> + Send + 'static,
    {
        let Some(next) = next.detach() else {
            let text = "This agent cannot run more than one time inside of one run.";
            return Err(Error::new(ErrorKind::Unsupported, text).into());
        };
        let stop = StopToken::new();
        let mut request = context.request.clone();
        let caller = std::mem::replace(&mut request.stop, stop.clone());
        let (agent, metadata) = (context.agent.clone(), context.metadata.clone());
        let tools = context.tools.clone();
        let mut stream = AgentStream::generate_with(stop.clone(), move |out| {
            run(Self {
                agent,
                tools,
                metadata,
                next,
                stop,
                request,
                out,
                usage: CumulativeUsageProjector::new(),
            })
        });
        stream.follow(&caller);
        stream.ready().await?;
        context.reply = Some(stream);
        Ok(())
    }

    /// Who runs.
    pub(crate) fn agent(&self) -> &AgentInfo {
        &self.agent
    }

    /// What the parts around the agent tell each other.
    pub(crate) fn metadata(&self) -> &Values {
        &self.metadata
    }

    /// Stops the round that works, in order. No other round can begin.
    pub(crate) fn stop_token(&self) -> &StopToken {
        &self.stop
    }

    /// Starts the next round with this input.
    pub(crate) async fn open(&mut self, input: Vec<Message>) -> Result<Opened> {
        self.usage.complete_inner_stream();
        let mut request = self.request.clone();
        request.input = input;
        let mut context =
            AgentContext::new(self.agent.clone(), request).with_tools(self.tools.clone());
        context.metadata = self.metadata.clone();
        let next = self.next.next();
        let is_ended = match run_until_stopped(&next, &mut context, &self.stop).await {
            Ok(()) => false,
            Err(Halt::Stop) => true,
            Err(Halt::Fail(error)) => {
                // A middleware can fail, or hear of a stop, after the agent has begun. Then the agent ends in order.
                if let Some(mut reply) = context.reply.take()
                    && let Err(second) = reply.close().await
                {
                    tracing::warn!(error = %log_text(&second), "a round did not end well after a middleware failed");
                }
                return Err(error);
            }
        };
        let mut reply = context.reply;
        if let Some(reply) = &mut reply {
            reply.follow(&self.stop);
        }
        Ok(Opened { reply, is_ended })
    }

    /// Gives an update to the reader.
    pub(crate) async fn send(&mut self, mut update: AgentResponseUpdate) {
        self.usage.project(&mut update.contents);
        self.out.send(update).await;
    }

    /// Waits for work of the program, but not longer than until a stop.
    pub(crate) async fn until_stopped<T>(&self, work: impl Future<Output = T>) -> Result<T> {
        until_stopped(&self.stop, work).await
    }
}

/// Waits for the work or for the stop, whichever comes first.
pub(crate) async fn until_stopped<T>(stop: &StopToken, work: impl Future<Output = T>) -> Result<T> {
    tokio::select! {
        biased;
        end = work => Ok(end),
        reason = stop.stopped() => {
            let text = format!("The work was stopped: {}.", reason.as_str());
            Err(Error::new(ErrorKind::Cancelled, text).with_detail(reason))
        }
    }
}

/// Which messages of the rounds the final answer has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// The ones of all rounds, as the reader of the stream saw them.
    All,
    /// Only the ones of the last round.
    Last,
}

/// The answers of all rounds as one.
pub(crate) struct Total {
    keep: Keep,
    sum: AgentResponse,
}

impl Total {
    pub(crate) fn new(keep: Keep) -> Self {
        Self {
            keep,
            sum: AgentResponse::default(),
        }
    }

    /// Adds the answer of one round. The tokens are always the ones of all rounds.
    pub(crate) fn add(&mut self, mut answer: AgentResponse) {
        let before = std::mem::take(&mut self.sum);
        if self.keep == Keep::All {
            let mut messages = before.messages;
            messages.append(&mut answer.messages);
            answer.messages = messages;
            let mut properties = before.additional_properties;
            merge_properties(
                &mut properties,
                std::mem::take(&mut answer.additional_properties),
                true,
            );
            answer.additional_properties = properties;
        }
        if let Some(mut usage) = before.usage_details {
            let mut unmeasured = before.unmeasured_usage_counts;
            unmeasured.append(&mut answer.unmeasured_usage_counts);
            let later = answer.usage_details.take();
            usage.add_tracked(&later.unwrap_or_default(), &mut unmeasured);
            answer.usage_details = Some(usage);
            answer.unmeasured_usage_counts = unmeasured;
        }
        self.sum = answer;
    }

    /// Adds messages between two answers.
    pub(crate) fn add_messages(&mut self, messages: impl IntoIterator<Item = Message>) {
        if self.keep == Keep::All {
            self.sum.messages.extend(messages);
        }
    }

    /// The answer of the whole run. The end of the last round is the end of the run.
    pub(crate) fn finish(self) -> AgentResponse {
        self.sum
    }
}
