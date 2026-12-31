//! One run.

use std::collections::{HashMap, HashSet};

use a2a::{SendMessageRequest, StreamResponse, TaskState};
use agent_framework_agent::{HistoryMode, Providers, RunEnd};
use agent_framework_core::types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, Error, ErrorKind, Result,
};
use agent_framework_core::{Delivery, Emitter, RunRequest, Session, Turn};
use serde_json::Value;

use super::agent::Parts;
use super::input_request::request_ids;
use super::items::{Reader, place_of};
use super::request::{Call, Items};
use super::task::Seen;
use crate::convert::{A2ASession, TaskToken, message_to_a2a};

/// Sends the last message, or follows a task, and gives the answer.
pub(super) async fn run(
    agent: &Parts,
    mut request: RunRequest,
    out: Emitter<AgentResponseUpdate>,
) -> Result<AgentResponse> {
    let background = request.options.extra.get("background") == Some(&Value::Bool(true));
    let is_streamed = request.delivery == Delivery::Streamed;
    // Until the end of the run nobody else moves the place in the conversation. Else the end of an older run would write the old task
    // over a question that waits.
    let lease = request.session.as_ref().map(Session::begin_run);
    let _lease = lease.transpose()?;
    let (call, occurrence) = prepare(agent, &request)?;
    let session = request.session.take();
    // Providers always get a session. Without one of the caller it is lost after the run.
    let session = session.or_else(|| (!agent.providers.is_empty()).then(Session::new));
    let mut turn = Turn::default();
    turn.agent = agent.info.clone();
    turn.session = session.clone().unwrap_or_default();
    turn.options = request.options;
    turn.input = request.input;
    turn.values = request.values;
    let providers: &Providers = &agent.providers;
    providers.before_run(&mut turn, HistoryMode::AtEnd).await?;
    // The model and the tools are on the other side. Middleware can protect something, so a run without it must not start.
    if !turn.take_middleware().is_empty() {
        let text = "An A2A agent has no place for the middleware of a context provider. The other agent runs the model and the tools.";
        return Err(Error::new(ErrorKind::Middleware, text));
    }

    let mut answer = Answer {
        reader: Reader {
            agent: agent.info.clone(),
            background,
            streamed: is_streamed,
            occurrence,
        },
        place: session.map(Place::new),
        tasks: HashMap::new(),
        questions: HashSet::new(),
    };
    let mut joiner = AgentResponseJoiner::new();
    let can_stream = is_streamed && agent.can_stream;
    let mut items = Items::open(&agent.client, call, can_stream, background).await?;
    while let Some(item) = items.next(&agent.client).await? {
        for update in answer.read(item)? {
            joiner.push(update.clone())?;
            out.send(update).await;
        }
    }
    let turn = turn.finish(joiner.finish()?);
    let nothing = || Ok(());
    providers
        .after_run(&turn, HistoryMode::AtEnd, RunEnd::Run, &nothing)
        .await?;
    Ok(turn.answer)
}

/// The call of a run, and what stands for the id of a question that has none.
fn prepare(agent: &Parts, request: &RunRequest) -> Result<(Call, String)> {
    if let Some(token) = &request.options.continuation_token {
        let task_id = TaskToken::try_from(token)?.task_id;
        if !request.input.is_empty() {
            tracing::warn!("the run goes on with a task, so its new messages are not sent");
        }
        return Ok((Call::Follow(task_id.clone()), task_id));
    }
    let state = request.session.as_ref().map(A2ASession::of);
    let state = state.unwrap_or_default();
    let Some(message) = request.input.last() else {
        return Err(no_message(agent, &state));
    };
    let message = message_to_a2a(message, &state)?;
    let id = message.message_id.clone();
    let request = SendMessageRequest {
        message,
        configuration: None,
        metadata: agent.forwarded.metadata(&request.values)?,
        tenant: None,
    };
    Ok((Call::Send(Box::new(request)), id))
}

/// Old state never starts a run by itself. It only explains the mistake.
fn no_message(agent: &Parts, state: &A2ASession) -> Error {
    let name = agent.info.name.as_deref().unwrap_or(&agent.info.id);
    let mut text =
        format!("A2A agent '{name}' requires a real message or an explicit continuation token.");
    if *state != A2ASession::default() {
        let shown = |id: &Option<String>| {
            let quoted = id.as_ref().map(|id| format!("'{id}'"));
            quoted.unwrap_or_else(|| "None".to_owned())
        };
        let name = state.task_state.as_ref().and_then(state_name);
        text = format!(
            "{text} Session context: context_id={}, task_id={}, task_state={}.",
            shown(&state.context_id),
            shown(&state.task_id),
            name.as_deref().unwrap_or("None"),
        );
    }
    Error::new(ErrorKind::AgentInvalidRequest, text)
}

fn state_name(state: &TaskState) -> Option<String> {
    let name = serde_json::to_value(state).ok()?;
    name.as_str().map(str::to_owned)
}

/// What a run knows while the items come.
struct Answer {
    reader: Reader,
    place: Option<Place>,
    /// What the reader saw of each task. A task that ended is not here.
    tasks: HashMap<String, Seen>,
    /// The questions that the caller has already.
    questions: HashSet<String>,
}

impl Answer {
    fn read(&mut self, item: StreamResponse) -> Result<Vec<AgentResponseUpdate>> {
        if let Some(place) = &mut self.place {
            place.follow(&item)?;
        }
        let mut updates = match item {
            StreamResponse::Message(message) => vec![self.reader.message(message)?],
            StreamResponse::ArtifactUpdate(event) => {
                let (task_id, id) = (event.task_id.clone(), event.artifact.artifact_id.clone());
                let update = self.reader.artifact(event)?;
                if update.is_some() {
                    self.tasks.entry(task_id).or_default().artifacts.insert(id);
                }
                update.into_iter().collect()
            }
            StreamResponse::StatusUpdate(event) => {
                let is_end = event.status.state.is_terminal();
                let task_id = event.task_id.clone();
                let update = self.reader.status(event)?;
                if is_end && update.as_ref().is_some_and(|one| !one.contents.is_empty()) {
                    self.tasks.entry(task_id).or_default().end_text = true;
                }
                update.into_iter().collect()
            }
            StreamResponse::Task(task) => {
                let seen = if task.status.state.is_terminal() {
                    self.tasks.remove(&task.id)
                } else {
                    None
                };
                self.reader.task(task, &seen.unwrap_or_default())?
            }
        };
        updates.retain(|update| {
            let ids = request_ids(update);
            let is_new = ids.is_empty() || ids.iter().any(|id| !self.questions.contains(id));
            self.questions.extend(ids);
            is_new
        });
        Ok(updates)
    }
}

/// Keeps the session at the place of the conversation. The session has it before the caller sees the item, so a caller that stops
/// here can still answer a question of the other agent.
struct Place {
    session: Session,
    state: A2ASession,
}

impl Place {
    fn new(session: Session) -> Self {
        let state = A2ASession::of(&session);
        Self { session, state }
    }

    fn follow(&mut self, item: &StreamResponse) -> Result<()> {
        let (context_id, task_id, task_state) = place_of(item);
        let mut next = self.state.clone();
        if !context_id.is_empty() {
            let known = next.context_id.get_or_insert_with(|| context_id.to_owned());
            if known != context_id {
                let text = format!(
                    "The context_id returned from the A2A agent ('{context_id}') differs from the session's context_id \
                     ('{known}')."
                );
                return Err(Error::new(ErrorKind::AgentInvalidResponse, text));
            }
        }
        if let Some(task_id) = task_id.filter(|id| !id.is_empty()) {
            if next.task_id.as_deref() != Some(task_id) {
                next.task_id = Some(task_id.to_owned());
                // The old state belongs to the old task.
                next.task_state = None;
            }
            next.task_state = task_state.cloned().or(next.task_state);
        }
        if next != self.state && next.context_id.is_some() {
            next.save(&self.session);
        }
        self.state = next;
        Ok(())
    }
}
