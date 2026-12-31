//! The state of one run, in memory. What must survive the run is in the session.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use agent_framework_core::telemetry::{LogText, Telemetry, log_text};
use agent_framework_core::transcript::{Origin, Transcript};
use agent_framework_core::types::{
    ChatResponse, Content, Error, ErrorKind, Message, Result, UsageDetails,
};
use agent_framework_core::{
    ChatClient, ChatContext, ChatOptions, Compaction, Delivery, FinalReason, LiveTools,
    MessageSource, Middleware, PartialRun, RunControl, RunEvent, RunLimits, RunObserver, Session,
    StopReason, StopToken, ToolCall, ToolGate, Values, Verdict, join_tools,
};

use crate::approvals::saved_budget;
use crate::budget::Budget;
use crate::late::Late;
use crate::recovery::{Kept, Unfinished};
use crate::usage::Usage;
use crate::{HistoryOwner, LoopAnswer, LoopConfig, LoopRequest, RunEnd, RunSession, limits};

/// What does not change in a run.
pub(crate) struct Setup {
    pub(crate) client: Arc<dyn ChatClient>,
    pub(crate) config: Arc<LoopConfig>,
    pub(crate) limits: RunLimits,
    pub(crate) id: Arc<str>,
    pub(crate) session: RunSession,
    pub(crate) history: HistoryOwner,
    pub(crate) values: Values,
    pub(crate) chat_middleware: Vec<Arc<dyn Middleware<ChatContext>>>,
    pub(crate) tool_middleware: Vec<Arc<dyn Middleware<ToolCall>>>,
    pub(crate) gates: Vec<Arc<dyn ToolGate>>,
    pub(crate) compaction: Compaction,
    pub(crate) delivery: Delivery,
    pub(crate) control: RunControl,
    pub(crate) stop: StopToken,
    pub(crate) observer: Option<Arc<dyn RunObserver>>,
    pub(crate) late_messages: Option<Arc<dyn MessageSource>>,
}

impl Setup {
    /// The session for tools and middleware.
    pub(crate) fn session(&self) -> Option<&Session> {
        self.session.get()
    }

    /// Tells the observer, and waits for it.
    pub(crate) async fn observe(&self, event: RunEvent) -> Result<()> {
        let Some(observer) = &self.observer else {
            return Ok(());
        };
        match observer.event(&event).await {
            Verdict::Continue => Ok(()),
            Verdict::Stop(error) => Err(error),
        }
    }

    /// What a log line of this run says about an error.
    pub(crate) fn log_text<'a>(&self, error: &'a Error) -> LogText<'a> {
        log_text(error).shown_when(self.config.logs_private_data)
    }

    /// Fails when somebody stopped the run.
    pub(crate) fn check_stop(&self) -> Result<()> {
        self.stop
            .reason()
            .map_or(Ok(()), |reason| Err(stopped(&reason)))
    }

    /// Fails when the service has no streams and the run wants one.
    pub(crate) fn check_delivery(&self) -> Result<()> {
        let info = self.client.info();
        if !info.has_no_streams || !self.has_updates() {
            return Ok(());
        }
        let text = format!(
            "The service '{}' does not support streaming responses.",
            info.provider
        );
        Err(Error::new(ErrorKind::ChatClientInvalidRequest, text))
    }

    /// The reader gets updates only when the service sends its answers in parts.
    pub(crate) fn has_updates(&self) -> bool {
        self.delivery == Delivery::Streamed
    }
}

/// The error of a stopped run. Its detail is the [`StopReason`].
pub(crate) fn stopped(reason: &StopReason) -> Error {
    let text = format!("The work was stopped: {}.", reason.as_str());
    Error::new(ErrorKind::Cancelled, text).with_detail(reason.clone())
}

/// One run.
pub(crate) struct Run {
    pub(crate) setup: Arc<Setup>,
    /// The options of the next model call. The tools are in `tools`.
    pub(crate) options: ChatOptions,
    /// The tools of this run. A tool can change them; the next model call sees it.
    pub(crate) tools: LiveTools,
    pub(crate) budget: Budget,
    /// The limit that turned the tools off.
    pub(crate) limit: Option<FinalReason>,
    /// Batches in a row with an error.
    pub(crate) failed_batches: u32,
    /// The messages of the next model call.
    pub(crate) conversation: Transcript,
    /// The new messages of this run, for the caller.
    pub(crate) made: Vec<Arc<Message>>,
    /// Which messages of the conversation are in `made`, and where.
    pub(crate) made_places: crate::compacted::MadePlaces,
    /// Results that no accepted model call has carried yet.
    pub(crate) fresh_results: Vec<Content>,
    /// What the run needs for its record in the session.
    pub(crate) kept: Kept,
    pub(crate) usage: Usage,
    /// All model calls of this run so far.
    pub(crate) calls: u32,
    /// The text of the model call that failed.
    pub(crate) open_text: Option<String>,
    /// The tokens of the last model call that the service counted.
    pub(crate) last_usage: Option<UsageDetails>,
    /// The facts of the last answer, without its messages.
    pub(crate) last: ChatResponse,
    /// The late messages that the run has.
    pub(crate) late: Late,
    /// The revision of the session that the observer knows.
    pub(crate) saved_revision: Option<u64>,
}

impl Run {
    pub(crate) fn new(
        client: Arc<dyn ChatClient>,
        config: Arc<LoopConfig>,
        request: LoopRequest,
        stop: StopToken,
    ) -> Result<Self> {
        let config = with_switches(config, &request.values);
        let limits = request.limits.unwrap_or_else(|| config.limits.clone());
        limits::validate(&limits)?;
        let mut middleware = config.middleware.clone();
        middleware.extend(request.middleware);
        let mut options = request.options;
        let mut tools = Vec::new();
        join_tools(&mut tools, &std::mem::take(&mut options.tools))?;
        let mut conversation = Transcript::new();
        conversation.extend(request.messages);
        let saved = match &request.session {
            RunSession::Caller(session) => Some(session),
            _ => None,
        };
        let late = Late::default();
        let unfinished = request
            .stopped_run
            .zip(saved.filter(|_| request.history == HistoryOwner::Program))
            .map(|(run, session)| Unfinished::new(run, session.clone(), &late.owner));
        let kept = Kept::new(
            &conversation,
            request.request_keys,
            unfinished,
            &request.waiting,
        );
        let budget = saved_budget(saved, &*config.clock);
        let saved_revision = request.session.get().map(Session::revision);
        Ok(Self {
            setup: Arc::new(Setup {
                client,
                limits,
                id: uuid::Uuid::new_v4().to_string().into(),
                session: request.session,
                history: request.history,
                values: request.values,
                chat_middleware: middleware.chat,
                tool_middleware: middleware.tool,
                gates: middleware.gates,
                compaction: request.compaction.or(&config.compaction),
                delivery: request.delivery,
                control: RunControl::default(),
                stop,
                observer: request.observer,
                late_messages: request.late_messages,
                config,
            }),
            options,
            tools: LiveTools::new(tools),
            budget,
            limit: None,
            failed_batches: 0,
            conversation,
            made: Vec::new(),
            made_places: HashMap::new(),
            fresh_results: Vec::new(),
            kept,
            usage: Usage::default(),
            calls: 0,
            open_text: None,
            last_usage: None,
            last: ChatResponse::default(),
            late,
            saved_revision,
        })
    }

    /// The time when the run must end.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.budget.deadline(self.setup.limits.time?)
    }

    /// Takes over a complete answer with the results of its calls, and prepares the next model call.
    ///
    /// A service that keeps the conversation has the answer already. It gets only what is new.
    pub(crate) fn accept(&mut self, mut response: ChatResponse) {
        let messages = std::mem::take(&mut response.messages);
        let messages: Vec<Arc<Message>> = messages.into_iter().map(Arc::new).collect();
        if response.conversation_id.is_some() {
            self.conversation.clear();
        }
        for message in crate::recovery::next_input(&response, &messages) {
            // A message that is only for the service is none of the new ones.
            let place = messages.iter().position(|one| Arc::ptr_eq(one, &message));
            let key = self.conversation.push(message, Origin::Run);
            if let Some(place) = place {
                self.made_places.insert(key, self.made.len() + place);
            }
        }
        self.made.extend(messages);
        self.last = response;
    }

    /// Takes over the last answer of the run.
    pub(crate) fn accept_last(&mut self, mut response: ChatResponse) {
        let messages = std::mem::take(&mut response.messages);
        self.made.extend(messages.into_iter().map(Arc::new));
        self.last = response;
    }

    /// Tells the observer that the session has something new, so that the program can save it.
    pub(crate) async fn announce_session(&mut self) -> Result<()> {
        let revision = self.setup.session().map(Session::revision);
        if revision == self.saved_revision {
            return Ok(());
        }
        self.saved_revision = revision;
        self.setup.observe(RunEvent::SessionChanged).await
    }

    /// The answer of the run.
    pub(crate) fn finish(mut self, end: RunEnd) -> LoopAnswer {
        let mut response = ChatResponse {
            messages: self.made.into_iter().map(Arc::unwrap_or_clone).collect(),
            ..self.last
        };
        self.usage.write(&mut response);
        if response.conversation_id.as_deref() == Some(crate::LOCAL_HISTORY_CONVERSATION) {
            response.conversation_id = None;
        }
        LoopAnswer {
            response,
            end,
            conversation: self.conversation,
            recalled: self.kept.take_recalled(),
            made_places: self.made_places,
        }
    }

    /// Adds to an error what the run had made.
    pub(crate) fn fail(self, error: Error) -> Error {
        if self.calls == 0 && self.made.is_empty() {
            return error;
        }
        error.with_detail(PartialRun {
            messages: self.made.into_iter().map(Arc::unwrap_or_clone).collect(),
            usage: self.usage.sum().cloned(),
            model_calls: self.calls,
            open_text: self.open_text,
        })
    }
}

/// The switch for private data also counts for the log lines of the loop.
fn with_switches(mut config: Arc<LoopConfig>, values: &Values) -> Arc<LoopConfig> {
    if !config.logs_private_data && Telemetry::of(values).is_sensitive() {
        Arc::make_mut(&mut config).logs_private_data = true;
    }
    config
}
