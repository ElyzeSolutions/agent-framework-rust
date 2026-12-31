//! One run: the input goes to GitHub Copilot, and its events become the answer.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::{HistoryMode, finish_run};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Error, ErrorKind, FinishReason, Result, Role,
};
use agent_framework_core::{
    Delivery, Emitter, ResponseFormat, RunRequest, Session, StopToken, ToolContext, Turn,
    join_tools,
};
use copilot_sdk::MessageOptions;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tracing::Span;
use uuid::Uuid;

use crate::CopilotOptions;
use crate::agent::Parts;
use crate::answer::Answer;
use crate::approvals::{Answers, take_answers};
use crate::client::Connection;
use crate::desk::{Desk, Guard, State};
use crate::locks::{Id, Locks};
use crate::open::Open;
use crate::prompt::{attachments, messages, prompt};
use crate::session::{create, resume};
use crate::watch::Watch;
use crate::work::{Line, Work};

const TIMEOUT: Duration = Duration::from_mins(1);

pub(crate) async fn run(
    agent: &Parts,
    mut request: RunRequest,
    out: Emitter<AgentResponseUpdate>,
) -> Result<AgentResponse> {
    let settings = Settings::take(agent, &request)?;
    // A session that nobody else has can hold no question for a person.
    let can_wait = request.session.is_some();
    let session = request.session.take().unwrap_or_default();
    let mut locks = Locks::default();
    locks.add(Id::Session(session.clone())).await?;
    let _lease = session.begin_run()?;
    let conversation = conversation(&session)?;
    if let Some(id) = &conversation {
        locks.add(Id::Conversation(id.clone())).await?;
    }
    let input = std::mem::take(&mut request.input);
    let answers = take_answers(input, can_wait.then_some(&session), conversation.as_deref())?;
    if answers.messages.is_empty() && answers.decisions.is_empty() && !answers.left.is_empty() {
        // There is nothing new for Copilot, and it still waits.
        return waiting(agent, answers, &out).await;
    }
    let connection = agent.clients.start().await?;
    let run = Run {
        agent,
        settings,
        can_wait,
        session,
        is_streamed: request.delivery == Delivery::Streamed,
        out: &out,
    };
    run.all(request, answers, conversation, &connection, locks)
        .await
}

async fn waiting(
    agent: &Parts,
    answers: Answers,
    out: &Emitter<AgentResponseUpdate>,
) -> Result<AgentResponse> {
    let update = AgentResponseUpdate {
        role: Some(Role::ASSISTANT),
        agent_id: Some(agent.info.id.to_string()),
        author_name: agent.info.name.as_deref().map(str::to_owned),
        finish_reason: Some(FinishReason::TOOL_CALLS),
        ..AgentResponseUpdate::new(answers.left)
    };
    out.send(update.clone()).await;
    AgentResponse::from_updates([update])
}

fn conversation(session: &Session) -> Result<Option<String>> {
    match session.service_id() {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) => Ok(Some(id).filter(|id| !id.is_empty())),
        Some(_) => {
            let text = "Failed to create GitHub Copilot session: GitHubCopilotAgent expects a string service_session_id for session resumption.";
            Err(Error::new(ErrorKind::AgentInvalidRequest, text))
        }
    }
}

/// What a run can change.
struct Settings {
    options: CopilotOptions,
    model: Option<String>,
    schema: Option<Value>,
    timeout: Duration,
}

impl Settings {
    fn take(agent: &Parts, request: &RunRequest) -> Result<Self> {
        let refuse = |text: String| Err(Error::new(ErrorKind::InvalidValue, text));
        if let Some(name) = request.options.extra.keys().next() {
            if request.options.extra.contains_key("on_function_approval") {
                return refuse("on_function_approval is a security-sensitive option and must be set via default_options at agent construction time. It cannot be overridden per run.".to_owned());
            }
            return refuse(format!(
                "GitHubCopilotAgent does not know the option '{name}'. Give `CopilotOptions` as a value of the run."
            ));
        }
        let options = request.values.get::<CopilotOptions>();
        let options = options.cloned().unwrap_or_default();
        if options.on_pre_tool_use.is_some() && agent.approve.is_some() {
            return refuse("on_pre_tool_use cannot be combined with the deprecated on_function_approval (set via default_options). Remove on_function_approval and use on_pre_tool_use together with on_permission_request instead.".to_owned());
        }
        let format = request.options.response_format.clone();
        let format = format
            .or_else(|| options.response_format.clone())
            .or_else(|| agent.options.response_format.clone());
        let timeout = options.timeout.or(agent.options.timeout);
        Ok(Self {
            model: request.options.model.clone().or(options.model.clone()),
            schema: format.and_then(schema),
            timeout: timeout.unwrap_or(TIMEOUT),
            options,
        })
    }
}

fn schema(format: ResponseFormat) -> Option<Value> {
    match format {
        ResponseFormat::Text => None,
        ResponseFormat::JsonObject => Some(json!({ "type": "object" })),
        ResponseFormat::JsonSchema(format) => Some(format.schema.as_ref().clone()),
        ResponseFormat::Other(schema) => Some(schema.into()),
    }
}

/// A run that can start.
struct Run<'a> {
    agent: &'a Parts,
    settings: Settings,
    can_wait: bool,
    session: Session,
    is_streamed: bool,
    out: &'a Emitter<AgentResponseUpdate>,
}

impl Run<'_> {
    async fn all(
        &self,
        request: RunRequest,
        answers: Answers,
        conversation: Option<String>,
        connection: &Arc<Connection>,
        locks: Locks,
    ) -> Result<AgentResponse> {
        let has_input = !answers.messages.is_empty() || answers.decisions.is_empty();
        let stop = request.stop.clone();
        let turn = self.prepare(request, &answers).await?;
        let played = async {
            // Copilot goes on with the questions that wait. When there is none, it starts clean.
            let goes_on = !answers.decisions.is_empty();
            let (resumes, client) = (conversation.map(|id| (id, goes_on)), connection);
            let mut line = self.open(&turn, resumes, client, locks, stop).await?;
            let message = has_input.then(|| self.message(&turn));

            let mut work = Work {
                session: &self.session,
                out: self.is_streamed.then_some(self.out),
                answer: Answer::new(
                    &self.agent.info,
                    self.is_streamed,
                    self.settings.schema.is_some(),
                ),
                watch: Watch::new(answers.left),
            };
            let all = work.all(&mut line, answers.decisions, message);
            if self.is_streamed {
                all.await?;
            } else {
                let limit = self.settings.timeout;
                let late = |_| {
                    let text = format!(
                        "GitHub Copilot request failed: no answer after {} seconds",
                        limit.as_secs_f64()
                    );
                    Error::new(ErrorKind::TimedOut, text)
                };
                tokio::time::timeout(limit, all).await.map_err(late)??;
            }
            // The next run of this conversation waits until the providers have saved this one.
            let locks = line.open.close().await;
            Ok((work.answer.finish()?, locks))
        };
        let (answer, _locks) = match played.await {
            Ok((answer, locks)) => (Ok(answer), Some(locks)),
            Err(error) => (Err(error), None),
        };
        finish_run(&self.agent.providers, turn, answer).await
    }

    /// Runs the providers.
    async fn prepare(&self, request: RunRequest, answers: &Answers) -> Result<Turn> {
        let mut turn = Turn::default();
        turn.agent = self.agent.info.clone();
        turn.session = self.session.clone();
        turn.options = request.options;
        turn.values = request.values;
        turn.input.clone_from(&answers.messages);
        let providers = &self.agent.providers;
        providers.before_run(&mut turn, HistoryMode::AtEnd).await?;
        let middleware = turn.take_middleware();
        if !middleware.tool.is_empty() || !middleware.gates.is_empty() {
            let text = "GitHubCopilotAgent does not support function middleware contributed by context providers. Use Agent with a chat client when function middleware is required.";
            return Err(Error::new(ErrorKind::Middleware, text));
        }
        Ok(turn)
    }

    /// Starts the conversation, or goes on with it.
    async fn open(
        &self,
        turn: &Turn,
        resumes: Option<(String, bool)>,
        connection: &Arc<Connection>,
        mut locks: Locks,
        stop: StopToken,
    ) -> Result<Line> {
        let (tell, signals) = mpsc::unbounded_channel();
        let mut tools = self.agent.tools.clone();
        join_tools(&mut tools, &turn.options.tools)?;
        join_tools(&mut tools, &turn.tools)?;
        let (own, agents) = (&self.settings.options, &self.agent.options);
        let permissions = own.on_permission_request.as_ref();
        let guard = match &self.agent.approve {
            Some(approve) => Guard::Callback(Arc::clone(approve)),
            None if own.on_pre_tool_use.is_some() || agents.on_pre_tool_use.is_some() => {
                Guard::Caller
            }
            None => Guard::Person,
        };
        // The options are for this agent and its providers, not for its tools.
        let mut values = turn.values.clone();
        values.typed_mut().remove::<CopilotOptions>();
        let desk = Arc::new(Desk {
            can_wait: self.can_wait,
            permissions: permissions
                .or(agents.on_permission_request.as_ref())
                .cloned(),
            guard,
            tools,
            context: ToolContext {
                session: Some(self.session.clone()),
                values,
                run_id: Uuid::new_v4().to_string().into(),
                stop,
                ..ToolContext::default()
            },
            end: StopToken::new(),
            signals: tell,
            span: Mutex::new(Span::current()),
            state: Mutex::new(State::default()),
        });
        let model = self.settings.model.clone();
        let options = create(self.agent, own, model, self.is_streamed, &desk)?;
        let client = &connection.client;
        let prepared = match resumes {
            None => client.prepare_session(options),
            Some((id, goes_on)) => {
                let mut options = resume(&id, options);
                options.continue_pending_work = goes_on.then_some(true);
                client.prepare_resume_session(options)
            }
        };
        let prepared = prepared.map_err(not_created)?;
        // From here on no event is lost.
        let events = prepared.subscribe();
        let opened = prepared.start().await.map_err(not_created)?;
        let id = opened.id().to_string();
        // Nobody else knows a new conversation yet, so this does not wait.
        locks.add(Id::Conversation(id.clone())).await?;
        desk.state().locks = locks.ids();
        self.session.set_service_id(Some(id.clone().into()));
        let opened = Arc::new(opened);
        Ok(Line {
            open: Open::new(
                Arc::clone(&opened),
                Arc::clone(&desk),
                Arc::clone(connection),
                locks,
            ),
            session: opened,
            id,
            desk,
            events,
            signals,
        })
    }

    fn message(&self, turn: &Turn) -> MessageOptions {
        let messages = messages(turn);
        let mut options = MessageOptions::new(prompt(turn, &messages));
        options.attachments = attachments(&messages);
        options.response_schema.clone_from(&self.settings.schema);
        options
    }
}

fn not_created(error: copilot_sdk::Error) -> Error {
    let text = format!("Failed to create GitHub Copilot session: {error}");
    Error::new(ErrorKind::Agent, text).with_source(error)
}
