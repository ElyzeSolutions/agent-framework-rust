//! One run: the input goes to a Claude Code program, and its messages become the answer.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, Error, ErrorKind, FinishReason,
    JsonMap, Message, Result, Role,
};
use agent_framework_core::{Delivery, Emitter, RunRequest, Session, ToolContext};
use agent_framework_program::GRACE;
use serde_json::Value;
use tokio::time::timeout;
use uuid::Uuid;

use crate::agent::Parts;
use crate::approvals::{Approvals, deferred, keep, request as approval_request, take_answers};
use crate::client::{Shared, change, restore};
use crate::messages::{News, STRUCTURED_OUTPUT, end, read, result_error};
use crate::prompt::prompt;
use crate::tools::ToolServer;
use crate::wire::Link;

/// What a Claude Code that does not tell about a waiting call gets, so that it goes on.
const GO_ON: &str = "Continue from where you left off.";

pub(crate) async fn run(
    agent: &Parts,
    request: RunRequest,
    out: Emitter<AgentResponseUpdate>,
) -> Result<AgentResponse> {
    let runtime = Runtime::read(&request)?;
    match &agent.client {
        Some(client) => run_given(agent, &client.0, request, &runtime, &out).await,
        None => run_own(agent, request, &runtime, &out).await,
    }
}

/// What a run can change.
struct Runtime {
    model: Option<String>,
    permission_mode: Option<String>,
}

impl Runtime {
    fn read(request: &RunRequest) -> Result<Self> {
        let extra = &request.options.extra;
        if extra.contains_key("on_function_approval") {
            let text = "on_function_approval is a security-sensitive option and must be set via default_options at agent construction time. It cannot be overridden per run.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let mode = extra.get("permission_mode").and_then(Value::as_str);
        Ok(Self {
            model: request.options.model.clone(),
            permission_mode: mode.map(str::to_owned),
        })
    }
}

/// A run with its own program.
async fn run_own(
    agent: &Parts,
    mut request: RunRequest,
    runtime: &Runtime,
    out: &Emitter<AgentResponseUpdate>,
) -> Result<AgentResponse> {
    // A session that nobody else has can hold no question for a person.
    let waits = request.session.is_some();
    let session = request.session.take().unwrap_or_default();
    // Two runs of a new session would start two conversations.
    let _lease = session.begin_run()?;
    let answers = take_answers(
        std::mem::take(&mut request.input),
        waits.then_some(&session),
    )?;
    let prompt = prompt_of(&answers.messages, answers.decision.is_some());
    let resume = conversation(&session)?;
    let more = &request.options.tools;
    let opened = agent
        .setup
        .open(resume.as_deref(), more, waits, answers.decision)
        .await;
    let (mut link, approvals) = opened.map_err(not_started)?;
    let mut turn = Turn {
        agent,
        session: &session,
        out,
        is_streamed: request.delivery == Delivery::Streamed,
        answer: AgentResponseJoiner::new(),
        properties: JsonMap::new(),
    };
    let ended = turn
        .all(&mut link, &request, runtime, prompt, &approvals, waits)
        .await;
    // Claude Code saves the conversation at its end, and the next run needs it.
    link.close().await;
    ended?;
    turn.finish()
}

/// A run with the program of the caller.
async fn run_given(
    agent: &Parts,
    client: &Shared,
    mut request: RunRequest,
    runtime: &Runtime,
    out: &Emitter<AgentResponseUpdate>,
) -> Result<AgentResponse> {
    let mut state = client.state.lock().await;
    let session = request.session.take();
    let session = session
        .or_else(|| state.session.clone())
        .unwrap_or_default();
    if let Some(bound) = &state.session
        && !is_same_conversation(bound, &session)
    {
        let text = "An injected ClaudeSDKClient represents a single Claude conversation and is bound to one session; it cannot be reused with a session that targets a different conversation. Omit `client=` so each run gets its own isolated client, or use a separate ClaudeAgent per session.";
        return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
    }
    let _lease = session.begin_run()?;
    let input = take_answers(std::mem::take(&mut request.input), None)?.messages;
    // The program leaves its place until the end of the run. After a run that stopped in the middle it would still answer the old
    // question, so then it ends, and the next run starts a new one.
    let (mut link, approvals) = if let Some(link) = state.link.take() {
        (link, Arc::default())
    } else {
        let resume = conversation(&session)?;
        let opened = client.setup.open(resume.as_deref(), &[], false, None);
        opened.await.map_err(not_started)?
    };
    state.session = Some(session.clone());
    let mut turn = Turn {
        agent,
        session: &session,
        out,
        is_streamed: request.delivery == Delivery::Streamed,
        answer: AgentResponseJoiner::new(),
        properties: JsonMap::new(),
    };
    let ended = turn
        .all(
            &mut link,
            &request,
            runtime,
            Some(prompt(&input)),
            &approvals,
            false,
        )
        .await;
    if let Err(error) = ended {
        link.close().await;
        return Err(error);
    }
    // The next run can be for another person. A run that does not come to this point takes its program with it.
    let back = restore(
        &mut link,
        &client.setup.options,
        runtime.model.is_some(),
        runtime.permission_mode.is_some(),
    );
    if let Ok(Ok(())) = timeout(GRACE, back).await {
        state.link = Some(link);
    } else {
        tracing::warn!(
            "Claude Code did not take back the options of the run. The next run starts a new program."
        );
        link.close().await;
    }
    turn.finish()
}

/// Two sessions are the same conversation when both have the same id of Claude Code, or none and the same own id.
fn is_same_conversation(bound: &Session, session: &Session) -> bool {
    match (bound.service_id(), session.service_id()) {
        (Some(bound), Some(session)) => bound == session,
        _ => bound.id() == session.id(),
    }
}

fn conversation(session: &Session) -> Result<Option<String>> {
    match session.service_id() {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) => Ok(Some(id)),
        Some(_) => {
            let text = "ClaudeAgent requires service_session_id to be a string";
            Err(Error::new(ErrorKind::AgentInvalidRequest, text))
        }
    }
}

fn not_started(error: Error) -> Error {
    if matches!(error.kind(), ErrorKind::InvalidValue) {
        return error;
    }
    let text = format!("Failed to start Claude SDK client: {}", error.message());
    Error::new(error.kind(), text).with_source(error)
}

/// `None`: there is only the answer of a person to a call that waits.
fn prompt_of(messages: &[Message], has_decision: bool) -> Option<String> {
    (!messages.is_empty() || !has_decision).then(|| prompt(messages))
}

/// The answer that grows.
struct Turn<'a> {
    agent: &'a Parts,
    session: &'a Session,
    out: &'a Emitter<AgentResponseUpdate>,
    is_streamed: bool,
    answer: AgentResponseJoiner,
    properties: JsonMap,
}

impl Turn<'_> {
    async fn all(
        &mut self,
        link: &mut Link,
        request: &RunRequest,
        runtime: &Runtime,
        prompt: Option<String>,
        approvals: &Approvals,
        waits: bool,
    ) -> Result<()> {
        link.host().tools.begin(ToolContext {
            session: Some(self.session.clone()),
            values: request.values.clone(),
            run_id: Uuid::new_v4().to_string().into(),
            stop: request.stop.clone(),
            ..ToolContext::default()
        });
        let is_verbatim = match &self.agent.client {
            Some(client) => client.options().verbatim_prompts,
            None => self.agent.setup.options.verbatim_prompts,
        };
        // A call that waited starts at once. When a new message waits behind it, no other call can wait in its place.
        let reruns = link.is_busy();
        approvals.set_can_wait(waits && prompt.is_none());
        change(
            link,
            runtime.model.as_deref(),
            runtime.permission_mode.as_deref(),
        )
        .await?;
        if reruns {
            let waits_again = self.read(link).await?;
            if prompt.is_none() || waits_again {
                return Ok(());
            }
        }
        approvals.set_can_wait(waits);
        // The work so far belongs to the message before, and so does its value.
        self.properties.remove(STRUCTURED_OUTPUT);
        link.prompt(prompt.as_deref().unwrap_or(GO_ON), is_verbatim);
        self.read(link).await?;
        Ok(())
    }

    /// Reads until Claude Code says that it is done. `true`: a call waits for a person.
    async fn read(&mut self, link: &mut Link) -> Result<bool> {
        while let Some(message) = link.next().await? {
            if let Some(error) = link.host().tools.take_abort() {
                return Err(error);
            }
            match read(message)? {
                News::Nothing => {}
                News::Part(part) => self.send(*part).await?,
                News::End(result) => {
                    let ended = self.end(&result, &link.host().tools);
                    return ended.await;
                }
            }
        }
        // Only the result says that the answer is complete, also when the program ended well.
        Err(link.ended().await.unwrap_or_else(|| {
            let text = "Claude Code ended before the answer was complete.";
            Error::new(ErrorKind::AgentInvalidResponse, text)
        }))
    }

    async fn end(&mut self, result: &JsonMap, tools: &ToolServer) -> Result<bool> {
        if let Some(error) = result_error(result) {
            return Err(error);
        }
        // The next run goes on with this conversation.
        if let Some(id) = result
            .get("session_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            self.session.set_service_id(Some(id.into()));
        }
        if let Some(value) = result
            .get(STRUCTURED_OUTPUT)
            .filter(|value| !value.is_null())
        {
            self.properties
                .insert(STRUCTURED_OUTPUT.to_owned(), value.clone());
        }
        let waiting = deferred(result);
        let waits = waiting.is_some();
        if let Some((id, name, input)) = waiting {
            let request = approval_request(self.session, &id, &name, input);
            let request = request.with_forced_arguments(tools.forced(&name));
            keep(self.session, &request)?;
            let part = AgentResponseUpdate {
                role: Some(Role::ASSISTANT),
                finish_reason: Some(FinishReason::TOOL_CALLS),
                ..AgentResponseUpdate::new(vec![request])
            };
            self.send(part).await?;
        }
        if let Some(part) = end(result) {
            self.send(part).await?;
        }
        Ok(waits)
    }

    async fn send(&mut self, mut part: AgentResponseUpdate) -> Result<()> {
        part.agent_id = Some(self.agent.info.id.to_string());
        part.author_name = part
            .role
            .as_ref()
            .and(self.agent.info.name.as_deref())
            .map(str::to_owned);
        self.answer.push(part.clone())?;
        if self.is_streamed {
            self.out.send(part).await;
        }
        Ok(())
    }

    fn finish(self) -> Result<AgentResponse> {
        let mut answer = self.answer.finish()?;
        answer.agent_id = Some(self.agent.info.id.to_string());
        answer.additional_properties.extend(self.properties);
        Ok(answer)
    }
}
