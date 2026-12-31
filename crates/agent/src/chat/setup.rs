//! From the request of a caller to the request of the tool loop.

use std::collections::BTreeSet;

use agent_framework_core::types::{Error, Result};
use agent_framework_core::{
    Agent as _, ChatOptions, MiddlewareSet, RunRequest, Session, Tool, Turn, Values, join_tools,
};
use agent_framework_engine::{HistoryOwner, LoopRequest, RequestKeys, RunSession};

use super::ChatAgent;
use super::conversation::Conversation;
use super::finish::{Finish, Save};
use super::source::Sources;
use crate::{ForRun, HistoryMode, RunEnd};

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
}

impl OwnKeys {
    /// These keys have handles of a service.
    #[must_use]
    pub fn new<K: Into<String>>(session: impl IntoIterator<Item = K>) -> Self {
        Self {
            session: session.into_iter().map(Into::into).collect(),
            approvals: BTreeSet::new(),
        }
    }

    /// These keys have approvals.
    #[must_use]
    pub fn with_approvals<K: Into<String>>(mut self, keys: impl IntoIterator<Item = K>) -> Self {
        self.approvals.extend(keys.into_iter().map(Into::into));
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

/// Does everything that comes before the first model call. An error leaves the session as it was, except for what a provider wrote.
pub(super) async fn prepare(
    agent: &ChatAgent,
    mut request: RunRequest,
) -> Result<(LoopRequest, Finish)> {
    let settings = &agent.0.settings;
    let lease = request.session.as_ref().map(Session::begin_run);
    let lease = lease.transpose()?;
    // The end of the run says it to this run only. A tool of the run can start other agents.
    let end = request.values.typed_mut().remove::<RunEnd>();
    let mut merged = settings.options.merge(&request.options);
    let client = agent.client().info();
    let conversation = Conversation::settle(&mut merged, request.session.as_ref(), client)?;
    let providers = agent.0.providers.for_run(ForRun {
        has_session: request.session.is_some(),
        continues: conversation.continues,
        service_keeps: conversation.service_keeps,
    });
    let session = match &request.session {
        Some(session) => RunSession::Caller(session.clone()),
        None if providers.is_empty() => RunSession::None,
        None => RunSession::Private(Session::new()),
    };
    let mode = HistoryMode::AtEnd;

    let mut turn = Turn::default();
    turn.agent = agent.info().clone();
    turn.session = session.get().cloned().unwrap_or_default();
    turn.options.clone_from(&request.options);
    turn.options
        .conversation_id
        .clone_from(&merged.conversation_id);
    turn.input = std::mem::take(&mut request.input);
    turn.values = request.values.clone();
    providers.before_run(&mut turn, mode).await?;

    let mut options = with_providers(&settings.options, &mut turn).merge(&request.options);
    options.conversation_id = merged.conversation_id;
    options.extra = merged.extra;
    options.tools = all_tools(
        &options.tools,
        &settings.sources,
        &turn.values,
        session.get(),
    )
    .await?;

    let mut middleware = settings.middleware.clone();
    middleware.extend(std::mem::take(&mut request.middleware));
    let values = values_of_run(agent, &middleware, request.values);
    middleware.extend(turn.take_middleware());
    let loop_request = LoopRequest {
        messages: providers.transcript(&turn).for_call(),
        options,
        session,
        history: if conversation.service_keeps {
            HistoryOwner::Unknown
        } else {
            HistoryOwner::Program
        },
        request_keys: RequestKeys::default(),
        values,
        middleware,
        delivery: request.delivery,
        limits: request.limits,
        compaction: request.compaction.or(&settings.compaction),
        stop: request.stop,
        observer: request.observer,
        late_messages: request.late_messages,
    };
    let save = Save {
        providers,
        turn,
        mode,
        end: end.unwrap_or_default(),
        lease,
    };
    Ok((loop_request, Finish::new(agent.info().clone(), save)))
}

/// Adds the instructions and the tools of the providers to the options of the agent.
fn with_providers(options: &ChatOptions, turn: &mut Turn) -> ChatOptions {
    let mut options = options.clone();
    for more in std::mem::take(&mut turn.instructions) {
        options.instructions = Some(match options.instructions.take() {
            Some(known) => known.join(more),
            None => more,
        });
    }
    options.tools.append(&mut turn.tools);
    options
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

/// The values for tools, middleware and the transport: the ones of the caller, and who runs.
fn values_of_run(agent: &ChatAgent, middleware: &MiddlewareSet, values: Values) -> Values {
    let keys = OwnKeys::new(agent.session_keys()).with_approvals(approval_keys(middleware));
    values.with(agent.info().clone()).with(keys)
}
