//! A small agent around the tool loop. It does only what a test of the loop needs from an agent: providers, history and session.

use std::sync::Arc;

use agent_framework_core::transcript::{Entry, MessageList, Origin};
use agent_framework_core::types::{AgentResponse, ChatResponse, Message, Result};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatContext, ChatOptions, Compaction, ContextProvider, Delivery,
    History, MessageSource, Middleware, MiddlewareSet, RunObserver, SaveContext, Session,
    StopToken, Tool, ToolCall, Turn, Values, share,
};
use agent_framework_engine::{
    CallHistory, HistoryOwner, LoopAnswer, LoopConfig, LoopRequest, LoopStream, NamedMessages,
    RunInput, RunSession, SaveEachCall, SaveGate, SavedCall, ToolLoop, run_saved,
};
use futures_util::StreamExt as _;

use crate::{FakeClient, Played, SessionLog, in_time, options};

/// A small agent. The model is a [`FakeClient`].
#[derive(Clone)]
pub struct TestAgent {
    /// The model.
    pub client: FakeClient,
    /// The settings of the loop.
    pub config: LoopConfig,
    /// The options of each run.
    pub options: ChatOptions,
    /// Middleware of the agent. The one of the providers is inside of it.
    pub middleware: MiddlewareSet,
    /// How a request becomes smaller.
    pub compaction: Compaction,
    /// Saves after each model call, and not one time at the end.
    pub saves_each_call: bool,
    /// Holds the saves back.
    pub gate: Option<SaveGate>,
    /// Stops the runs.
    pub stop: StopToken,
    /// Gives the runs messages while they work.
    pub late_messages: Option<Arc<dyn MessageSource>>,
    /// Sees the steps of the runs.
    pub observer: Option<Arc<dyn RunObserver>>,
    /// Values of the program for the tools.
    pub values: Values,
    providers: Vec<Arc<dyn ContextProvider>>,
}

/// A run that is prepared and has not started.
struct Prepared {
    request: LoopRequest,
    turn: Turn,
    left: Vec<Message>,
}

impl TestAgent {
    /// An agent without a history of its own.
    #[must_use]
    pub fn new(client: &FakeClient, tools: &[Tool]) -> Self {
        Self {
            client: client.clone(),
            config: LoopConfig::default(),
            options: options(tools),
            middleware: MiddlewareSet::new(),
            compaction: Compaction::default(),
            saves_each_call: false,
            gate: None,
            stop: StopToken::new(),
            late_messages: None,
            observer: None,
            values: Values::default(),
            providers: Vec::new(),
        }
    }

    /// An agent with its history in the session.
    #[must_use]
    pub fn with_history(client: &FakeClient, tools: &[Tool]) -> Self {
        Self::new(client, tools).provider(History::new(SessionLog))
    }

    /// Adds a context provider or a history.
    #[must_use]
    pub fn provider(mut self, provider: impl ContextProvider + 'static) -> Self {
        self.providers.push(share(provider, |it| it));
        self
    }

    /// Adds chat middleware inside of the middleware that is there.
    #[must_use]
    pub fn chat(mut self, middleware: impl Middleware<ChatContext> + 'static) -> Self {
        self.middleware = self.middleware.with_chat(middleware);
        self
    }

    /// Adds tool middleware inside of the middleware that is there.
    #[must_use]
    pub fn tool(mut self, middleware: impl Middleware<ToolCall> + 'static) -> Self {
        self.middleware = self.middleware.with_tool(middleware);
        self
    }

    /// Changes the settings of the loop.
    #[must_use]
    pub fn config(mut self, change: impl FnOnce(&mut LoopConfig)) -> Self {
        change(&mut self.config);
        self
    }

    /// Saves after each model call.
    #[must_use]
    pub fn each_call(mut self) -> Self {
        self.saves_each_call = true;
        self
    }

    fn histories(&self) -> Histories {
        let histories = self
            .providers
            .iter()
            .filter_map(ContextProvider::as_history);
        Histories(histories.cloned().collect())
    }

    fn service_keeps(&self) -> bool {
        let store = self.options.store;
        store.unwrap_or(self.client.info().stores_by_default)
    }

    async fn prepare(&self, session: &Session, input: Vec<Message>) -> Result<Prepared> {
        let histories = self.histories();
        let service_keeps = self.service_keeps();
        let saves_each_call = self.saves_each_call && !histories.0.is_empty();
        let mut options = self.options.clone();
        if let Some(id) = session.service_id().as_ref().and_then(|id| id.as_str()) {
            options.conversation_id = Some(id.to_owned());
        }
        if saves_each_call {
            SaveEachCall::check(service_keeps, options.conversation_id.is_some())?;
        }
        let start = RunInput::read(session, input)?;
        let mut turn = Turn::default();
        turn.session = session.clone();
        turn.input.clone_from(&start.new);
        turn.continues = options.conversation_id.is_some();
        for provider in &self.providers {
            match provider.as_history() {
                None => provider.before_run(&mut turn).await?,
                Some(history) if history.load && !(saves_each_call && service_keeps) => {
                    let messages = history.store.load(session).await?;
                    turn.add_messages(history.store.id(), messages);
                }
                Some(_) => {}
            }
        }
        let mut list = MessageList::default();
        let entries = list.entries_mut();
        for (id, messages) in turn.context() {
            let is_history = histories.0.iter().any(|one| one.store.id() == &**id);
            let origin = if is_history {
                Origin::History(Arc::clone(id))
            } else {
                Origin::Context(Arc::clone(id))
            };
            let messages = messages.iter().cloned();
            entries.extend(messages.map(|message| Entry::new(message, origin.clone())));
        }
        // Only a history can have the messages of a failed run.
        let known: Vec<_> = entries
            .iter()
            .filter(|entry| matches!(entry.origin, Origin::History(_)))
            .map(|entry| Arc::clone(&entry.message))
            .collect();
        let mut start = start;
        start.left.drain(..overlap(&known, &start.left));
        entries.extend(start.entries_left());
        let input = turn.input.iter().cloned();
        entries.extend(input.map(|message| Entry::new(message, Origin::Input)));
        for provider in &self.providers {
            provider.context_ready(&mut turn, &list)?;
        }
        let mut middleware = self.middleware.clone();
        if self.saves_each_call {
            let own = SaveEachCall::new(Arc::new(histories), session.clone(), service_keeps);
            let own = match &self.gate {
                Some(gate) => own.with_gate(gate.clone()),
                None => own,
            };
            middleware = middleware.with_chat(own);
        }
        middleware.extend(turn.take_middleware());
        options.tools.append(&mut turn.tools);
        for more in std::mem::take(&mut turn.instructions) {
            options.instructions = Some(match options.instructions.take() {
                Some(known) => known.join(more),
                None => more,
            });
        }
        let request = LoopRequest {
            messages: list,
            options,
            session: RunSession::Caller(session.clone()),
            history: if service_keeps {
                HistoryOwner::Unknown
            } else {
                HistoryOwner::Program
            },
            request_keys: start.keys,
            middleware,
            compaction: self.compaction.clone(),
            stop: self.stop.clone(),
            late_messages: self.late_messages.clone(),
            observer: self.observer.clone(),
            values: self.values.clone(),
            ..LoopRequest::default()
        };
        Ok(Prepared {
            request,
            turn,
            left: start.left,
        })
    }

    /// Starts a run and gives its stream. Nothing is saved at its end: use it to drop or to stop a stream.
    ///
    /// # Errors
    ///
    /// The run cannot start.
    pub async fn open(&self, session: &Session, input: Vec<Message>) -> Result<LoopStream> {
        let prepared = self.prepare(session, input).await?;
        let request = prepared.request.with_delivery(Delivery::Streamed);
        Ok(self.tool_loop()?.run(request))
    }

    fn tool_loop(&self) -> Result<ToolLoop> {
        ToolLoop::new(self.client.clone(), self.config.clone())
    }

    /// Runs one time with this input, and saves after a good run.
    pub async fn run<I>(&self, session: &Session, input: I, is_streamed: bool) -> Played
    where
        I: IntoIterator,
        I::Item: Into<Message>,
    {
        let input = input.into_iter().map(Into::into).collect();
        let mut updates = Vec::new();
        let end = in_time(async {
            let Prepared {
                request,
                turn,
                left,
            } = self.prepare(session, input).await?;
            let delivery = if is_streamed {
                Delivery::Streamed
            } else {
                Delivery::Whole
            };
            let mut stream = self.tool_loop()?.run(request.with_delivery(delivery));
            while let Some(update) = stream.next().await {
                updates.push(update?);
            }
            let answer = stream.finish().await?;
            self.save(turn, left, &answer).await?;
            Ok(answer)
        });
        let end = end.await;
        Played { updates, end }
    }

    async fn save(&self, mut turn: Turn, left: Vec<Message>, answer: &LoopAnswer) -> Result<()> {
        let left = left.into_iter().chain(answer.recalled.clone());
        turn.input.splice(0..0, left);
        let session = turn.session.clone();
        let response: &ChatResponse = &answer.response;
        let answer = AgentResponse {
            messages: response.messages.clone(),
            response_id: response.response_id.clone(),
            ..AgentResponse::default()
        };
        let turn = Arc::new(turn.finish(answer));
        let providers = self.providers.clone();
        let histories = self.histories();
        let saves_each_call = self.saves_each_call && !histories.0.is_empty();
        let work = async move {
            for provider in providers.iter().rev() {
                if provider.as_history().is_none() {
                    provider.after_run(&turn).await?;
                }
            }
            if saves_each_call {
                return run_saved(&session, []);
            }
            let (context, input) = (&turn.context, &turn.input);
            histories
                .save_part(&session, context, input, &turn.answer.messages)
                .await?;
            let context = turn.context.iter().flat_map(|(_, messages)| messages);
            run_saved(&session, context.chain(input).chain(&turn.answer.messages))
        };
        match &self.gate {
            Some(gate) => gate.save(work).await,
            None => work.await,
        }
    }
}

/// How many messages at the start of `new` are the last ones of `known`.
fn overlap(known: &[Arc<Message>], new: &[Message]) -> usize {
    let is_same = |one: &Message, other: &Message| {
        one.role == other.role
            && serde_json::to_value(&one.contents).ok()
                == serde_json::to_value(&other.contents).ok()
    };
    let most = known.len().min(new.len());
    let fits = |count: &usize| {
        let end = known.iter().skip(known.len() - count);
        end.zip(new).all(|(one, other)| is_same(one, other))
    };
    (1..=most).rev().find(fits).unwrap_or_default()
}

/// The histories of the agent.
#[derive(Clone)]
struct Histories(Vec<History>);

impl Histories {
    async fn save_part(
        &self,
        session: &Session,
        context: &[NamedMessages],
        input: &[Message],
        answer: &[Message],
    ) -> Result<()> {
        for history in self.0.iter().rev() {
            let mut messages = Vec::new();
            for (id, context) in context {
                let is_history = self.0.iter().any(|one| one.store.id() == &**id);
                if !is_history && history.save_context == SaveContext::All {
                    messages.extend_from_slice(context);
                }
            }
            if history.save_input {
                messages.extend_from_slice(input);
            }
            if history.save_answers {
                messages.extend_from_slice(answer);
            }
            if !messages.is_empty() {
                history.store.save(session, &messages).await?;
            }
        }
        Ok(())
    }
}

impl CallHistory for Histories {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn read_ids(&self) -> Vec<Arc<str>> {
        let readable = self.0.iter().filter(|history| history.load);
        readable.map(|history| history.store.id().into()).collect()
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<NamedMessages>>> {
        Box::pin(async {
            let mut loaded = Vec::new();
            for history in self.0.iter().filter(|history| history.load) {
                let messages = history.store.load(session).await?;
                loaded.push((history.store.id().into(), messages));
            }
            Ok(loaded)
        })
    }

    fn save<'a>(&'a self, session: &'a Session, call: &'a SavedCall) -> BoxFuture<'a, Result<()>> {
        Box::pin(self.save_part(session, &call.context, &call.input, &call.response.messages))
    }
}
