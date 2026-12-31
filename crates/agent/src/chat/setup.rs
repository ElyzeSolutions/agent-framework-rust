//! From the request of a caller to the request of the tool loop.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{
    Agent as _, ChatOptions, Delivery, MessageSource, MiddlewareSet, RecordTools, RunRequest,
    Session, SkipHistories, StopToken, Tool, Turn, Values, join_tools,
};
use agent_framework_engine::{
    HeldTurn, LoopRequest, RunSession, SaveEachCall, SaveGate, SessionInbox, StoppedRun, ToolLoop,
};

use agent_framework_telemetry::{RunFacts, RunSpan};

use super::ChatAgent;
use super::builder::take_tool_values;
use super::conversation::Conversation;
use super::each_call::Histories;
use super::finish::{Finish, Save, author_of};
use super::for_run::{self, RunHistory};
use super::input;
use super::record::ToolRecord;
use super::source::{self, Sources};
use super::stopped::{LastTry, Lease, Question, SaveStoppedRuns};
use crate::outside::forget_outer_gate;
use crate::providers::with_additions;
use crate::{CurrentSession, ForRun, HistoryMode, Providers, RunEnd};

/// The keys of the session that belong to the agent that runs. A tool finds it in the values of the run.
///
/// The agent makes it new for each run, so a value of the caller never counts. A program needs it only to call an
/// [`AgentTool`](crate::AgentTool) that shares its session outside of a run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OwnKeys {
    /// Handles of a service.
    pub session: BTreeSet<String>,
    /// Approvals.
    pub approvals: BTreeSet<String>,
    /// Conversations.
    pub histories: BTreeSet<String>,
}

impl OwnKeys {
    /// These keys have handles of a service.
    #[must_use]
    pub fn new<K: Into<String>>(session: impl IntoIterator<Item = K>) -> Self {
        Self {
            session: session.into_iter().map(Into::into).collect(),
            ..Self::default()
        }
    }

    /// These keys have approvals.
    #[must_use]
    pub fn with_approvals<K: Into<String>>(mut self, keys: impl IntoIterator<Item = K>) -> Self {
        self.approvals.extend(keys.into_iter().map(Into::into));
        self
    }

    /// These keys have conversations.
    #[must_use]
    pub fn with_histories<K: Into<String>>(mut self, keys: impl IntoIterator<Item = K>) -> Self {
        self.histories.extend(keys.into_iter().map(Into::into));
        self
    }
}

/// The keys in which the middleware keeps approvals.
pub(super) fn approval_keys(middleware: &MiddlewareSet) -> Vec<String> {
    let agent = middleware.agent.iter().flat_map(|one| one.session_keys());
    let chat = middleware.chat.iter().flat_map(|one| one.session_keys());
    let tool = middleware.tool.iter().flat_map(|one| one.session_keys());
    let keys: BTreeSet<String> = agent.chain(chat).chain(tool).collect();
    keys.into_iter().collect()
}

/// Opens the span of the run.
pub(super) fn span(agent: &ChatAgent, request: &mut RunRequest) -> RunSpan {
    let RunRequest {
        input,
        session,
        options,
        values,
        stop,
        ..
    } = request;
    RunSpan::open(values, || {
        let mut facts = RunFacts::new(agent.info(), input);
        let settings = &agent.0.settings;
        if let Some(provider) = &settings.telemetry_provider {
            facts.provider = provider;
        }
        facts.options = settings.options.merge(options);
        let id = session.as_ref().and_then(Session::service_id);
        facts.conversation = id.and_then(|id| id.as_str().map(str::to_owned));
        facts.stop = stop.clone();
        facts
    })
}

/// Does everything that comes before the first model call. An error leaves the session as it was, except for what a provider wrote.
pub(super) async fn prepare(
    agent: &ChatAgent,
    mut request: RunRequest,
    last: &LastTry,
) -> Result<(ToolLoop, LoopRequest, Finish)> {
    let settings = &agent.0.settings;
    let mut lease = Lease::new(request.take_session()?);
    // The end of the run says it to this run only. A tool of the run can start other agents.
    let end = request.values.typed_mut().remove::<RunEnd>();
    let gate = take_gate(&mut request).await?;
    let saves_stopped = request.values.typed_mut().remove::<SaveStoppedRuns>();
    let sources = source::for_run(&settings.sources, &mut request.values);
    let is_asked = request.values.typed_mut().remove::<RecordTools>().is_some();
    add_tool_values(agent, &mut request);
    let mut merged = settings.options.merge(&request.options);
    let own_model = &request.options;
    let tool_loop = for_run::tool_loop(agent, &mut request.values, &mut merged, own_model)?;
    let client = tool_loop.client().info();
    let conversation = Conversation::settle(&mut merged, request.session.as_ref(), client)?;
    let providers = providers_of_run(agent, &mut request, conversation, gate.as_ref())?;
    let session = run_session(request.session.as_ref(), &providers);
    let saves_each_call = settings.saves_each_call && providers.histories().next().is_some();
    let mode = history_mode(saves_each_call, conversation)?;
    let mut start = input::read(
        &providers,
        session.get(),
        std::mem::take(&mut request.input),
    )?;

    let can_get_lost = !conversation.service_keeps && !conversation.continues;
    let stopped = (can_get_lost && !is_in_background(&merged))
        .then(|| stopped_run(agent, saves_stopped, gate.is_some(), &request.stop));
    // Declared behind the lease, so it is dropped before it.
    let asked = HeldTurn::question_of(providers.waiting()).unwrap_or_else(|| start.new.clone());
    let question = keep_question(stopped.as_ref(), &session, asked, last, &mut lease);

    let mut turn = new_turn(agent, &session, &request);
    let id = &merged.conversation_id;
    turn.options.conversation_id.clone_from(id);
    turn.input.clone_from(&start.new);
    turn.continues = conversation.continues;
    providers.before_run(&mut turn, mode).await?;
    let (messages, left) = input::conversation(&providers, &mut turn, &mut start)?;

    let mut options = options_of_run(&settings.options, &mut turn, &request.options, merged);
    options.tools = all_tools(&options.tools, &sources, &turn.values, session.get()).await?;

    let mut middleware = settings.middleware.clone();
    middleware.extend(std::mem::take(&mut request.middleware));
    let calls = settings
        .saves_each_call
        .then(|| Arc::new(Histories::new(providers.clone())));
    if let Some(calls) = calls.clone() {
        middleware = middleware.with_chat(each_call(calls, &turn, conversation, gate.as_ref()));
    }
    middleware.extend(turn.take_middleware());
    // The middleware of the providers has keys too.
    let values = values_of_run(
        agent,
        &middleware,
        &providers,
        of_caller(&session),
        request.values,
    );
    let record = (settings.records_tools || is_asked).then(ToolRecord::default);
    if let Some(record) = &record {
        middleware = middleware.with_chat(record.clone());
    }
    let late_messages = request.late_messages.or_else(|| inbox(&session));
    if let Some(question) = question {
        question.give();
    }
    let loop_request = LoopRequest {
        messages,
        options,
        session,
        history: conversation.owner(),
        request_keys: start.keys,
        waiting: providers.waiting().to_vec(),
        values,
        middleware,
        delivery: request.delivery,
        limits: request.limits,
        compaction: request.compaction.or(&settings.compaction),
        stop: request.stop.clone(),
        stopped_run: stopped.clone(),
        observer: request.observer,
        late_messages,
    };
    let save = Save {
        providers,
        turn,
        left,
        mode,
        calls,
        end: end.unwrap_or_default(),
        gate,
        lease,
        stopped,
        stop: request.stop,
    };
    let finish = Finish {
        agent: agent.info().clone(),
        save,
        hides_response_id: mode == HistoryMode::EachCall,
        record,
        is_live: request.delivery == Delivery::Streamed,
    };
    Ok((tool_loop, loop_request, finish))
}

/// The options with the additions of the providers. `settled` has what the run decided before them.
fn options_of_run(
    own: &ChatOptions,
    turn: &mut Turn,
    of_run: &ChatOptions,
    settled: ChatOptions,
) -> ChatOptions {
    let mut options = with_additions(own, turn).merge(of_run);
    options.conversation_id = settled.conversation_id;
    options.extra = settled.extra;
    options.model = settled.model;
    options
}

fn providers_of_run(
    agent: &ChatAgent,
    request: &mut RunRequest,
    conversation: Conversation,
    gate: Option<&SaveGate>,
) -> Result<Providers> {
    let mut providers = agent.0.providers.clone();
    if let Some(RunHistory(history)) = request.values.typed_mut().remove() {
        if conversation.continues {
            let text = "This run goes on with a conversation of the model service, so the history that overrides the one of the agent cannot be used. Leave the `RunHistory` out, or start a new session.";
            return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
        }
        providers = providers.with_run_history(history)?;
    }
    let providers = providers.for_run(ForRun {
        has_session: request.session.is_some(),
        continues: conversation.continues,
        service_keeps: conversation.service_keeps,
    });
    let providers = match (gate, &request.session) {
        (Some(gate), Some(session)) => providers.behind(gate.waiting(session)),
        _ => providers,
    };
    // It counts for this run only. A tool of the run can start other agents.
    match request.values.typed_mut().remove::<SkipHistories>() {
        Some(SkipHistories) => Ok(providers.without_loading()),
        None => Ok(providers),
    }
}

/// Takes the gate of a check out of the request. When a middleware runs the agent again, for example in a loop, this run needs the answer
/// of the one before.
async fn take_gate(request: &mut RunRequest) -> Result<Option<SaveGate>> {
    forget_outer_gate(&mut request.values);
    let gate = request.values.typed_mut().remove::<SaveGate>();
    if let Some(gate) = &gate {
        gate.start_run(request.session.as_ref()).await?;
    }
    Ok(gate)
}

fn each_call(
    calls: Arc<Histories>,
    turn: &Turn,
    conversation: Conversation,
    gate: Option<&SaveGate>,
) -> SaveEachCall {
    let saves = SaveEachCall::new(calls, turn.session.clone(), conversation.service_keeps);
    match gate {
        Some(gate) => saves.with_gate(gate.clone()),
        None => saves,
    }
}

/// The session that the caller can use again. One that the agent made for its providers is gone after the run.
fn of_caller(session: &RunSession) -> Option<Session> {
    match session {
        RunSession::Caller(session) => Some(session.clone()),
        _ => None,
    }
}

fn run_session(of_caller: Option<&Session>, providers: &Providers) -> RunSession {
    match of_caller {
        Some(session) => RunSession::Caller(session.clone()),
        None if providers.is_empty() => RunSession::None,
        None => RunSession::Private(Session::new()),
    }
}

/// The service goes on without a reader, and the caller gets the answer later.
fn is_in_background(options: &ChatOptions) -> bool {
    options.extra.get("background") == Some(&true.into())
}

/// Gets what must stay when a person stops the run. An answer that a middleware still has to allow is not a part of it. Without the
/// wish of the program, only a run that asks somebody something stays.
fn stopped_run(
    agent: &ChatAgent,
    wish: Option<SaveStoppedRuns>,
    has_gate: bool,
    stop: &StopToken,
) -> StoppedRun {
    let is_wanted = wish.map_or(agent.0.settings.saves_stopped_runs, |wish| wish.0);
    let run = if has_gate {
        StoppedRun::only_question(stop.clone())
    } else {
        StoppedRun::new(Some(author_of(agent.info()).into()), stop.clone())
    };
    if is_wanted { run } else { run.if_waiting() }
}

/// From here on, a run of the caller that ends too early leaves its question.
fn keep_question(
    stopped: Option<&StoppedRun>,
    session: &RunSession,
    input: Vec<Message>,
    last: &LastTry,
    lease: &mut Lease,
) -> Option<Question> {
    let (Some(stopped), RunSession::Caller(session)) = (stopped, session) else {
        return None;
    };
    last.set(stopped.clone());
    lease.keep_for(stopped.clone());
    if !stopped.keeps_each_end() {
        return None;
    }
    let question = Question::new(stopped.clone(), session.clone(), input);
    Some(question)
}

/// A local history of each call and an older conversation of the service do not fit together.
fn history_mode(saves_each_call: bool, conversation: Conversation) -> Result<HistoryMode> {
    if !saves_each_call {
        return Ok(HistoryMode::AtEnd);
    }
    let Conversation {
        service_keeps,
        continues,
    } = conversation;
    SaveEachCall::check(service_keeps, continues)?;
    Ok(if service_keeps {
        HistoryMode::EachCallInService
    } else {
        HistoryMode::EachCall
    })
}

/// The messages that wait in the session of the caller. Nobody can put one into a session that the agent made.
fn inbox(session: &RunSession) -> Option<Arc<dyn MessageSource>> {
    match session {
        RunSession::Caller(session) => Some(Arc::new(SessionInbox::new(session))),
        _ => None,
    }
}

/// All tools of the run. Two different ones with the same name are an error before the model is called.
async fn all_tools(
    known: &[Tool],
    sources: &Sources,
    values: &Values,
    session: Option<&Session>,
) -> Result<Vec<Tool>> {
    let mut tools = Vec::with_capacity(known.len());
    join_tools(&mut tools, known)?;
    for source in sources {
        let more = source.tools(values, session).await?;
        join_tools(&mut tools, &more).map_err(|error| {
            let text = format!(
                "{} Consider setting a `tool_name_prefix` on the tool source.",
                error.message()
            );
            Error::new(error.kind(), text)
        })?;
    }
    Ok(tools)
}

/// What the providers see before the run, still without the input.
fn new_turn(agent: &ChatAgent, session: &RunSession, request: &RunRequest) -> Turn {
    let mut turn = Turn::default();
    turn.agent = agent.info().clone();
    turn.session = session.get().cloned().unwrap_or_default();
    turn.options.clone_from(&request.options);
    turn.values = request.values.clone();
    turn
}

/// Adds the JSON for tools from the options of the agent and of the run. The run wins.
fn add_tool_values(agent: &ChatAgent, request: &mut RunRequest) {
    let of_run = take_tool_values(&mut request.options);
    let values = request.values.all_json_mut();
    values.extend(agent.0.settings.tool_values.clone());
    values.extend(of_run);
}

/// The values for tools, middleware and the transport: the ones of the caller, and who runs.
fn values_of_run(
    agent: &ChatAgent,
    middleware: &MiddlewareSet,
    providers: &Providers,
    session: Option<Session>,
    values: Values,
) -> Values {
    let keys = OwnKeys::new(agent.session_keys())
        .with_approvals(approval_keys(middleware))
        .with_histories(agent.history_keys())
        .with_histories(providers.histories().map(|one| one.store.id()));
    let mut values = values.with(agent.info().clone()).with(keys);
    match session {
        Some(session) => values = values.with(CurrentSession(session)),
        // The one of the caller is not the one of this run.
        None => drop(values.typed_mut().remove::<CurrentSession>()),
    }
    values
}
