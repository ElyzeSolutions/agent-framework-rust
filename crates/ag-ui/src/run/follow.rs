//! Runs the agent and turns its updates into events.

use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponseUpdate, Content, ContentKind, Error, ErrorKind,
    JsonMap, Message, Result,
};
use agent_framework_core::{
    Agent, ChatContext, ChatOptions, Halt, MiddlewareSet, RunRequest, StopToken, Tool, from_fn,
    keys,
};
use futures_util::StreamExt;
use serde_json::Value;

use super::context::{RunContext, run_values};
use super::payload::canonical;
use super::permits::{Permits, Settled};
use super::session::RunSession;
use super::start::{put_results, replace_answers, runs_here};
use super::watch::Watch;
use super::work::{Work, join_questions, result_event};
use super::{finish, record, shared_state};
use crate::approvals::{ApprovalOwner, ApprovalThread, NewApproval};
use crate::emit::{EventWriter, interrupt_id, is_hosted, is_replacement};
use crate::protocol::{Event, EventKind, RunInput};

const DISABLED: &str =
    "Function invocation is disabled; the approved tool remains pending for an explicit retry.";

/// The work for the agent.
pub(super) struct Task {
    pub(super) agent: Arc<dyn Agent>,
    pub(super) messages: Vec<Message>,
    /// The tools that the client runs.
    pub(super) tools: Vec<Tool>,
    pub(super) server_tools: Vec<Tool>,
    /// Results of approved calls that an earlier try ran.
    pub(super) kept_results: Vec<Content>,
    /// The questions that the decisions of this run ended.
    pub(super) closed: BTreeSet<String>,
    pub(super) facts: RunInput,
    pub(super) context: RunContext,
    /// The conversation before this run, for the snapshot.
    pub(super) before: Vec<JsonMap>,
    /// The stored questions that are still open.
    pub(super) questions: Vec<JsonMap>,
    pub(super) state: JsonMap,
    pub(super) session: RunSession,
    pub(super) permits: Permits,
    pub(super) stop: StopToken,
}

/// A run while the agent works.
pub(super) struct Live {
    pub(super) work: Work,
    pub(super) writer: EventWriter,
    pub(super) session: RunSession,
    pub(super) permits: Permits,
    pub(super) before: Vec<JsonMap>,
    pub(super) questions: Vec<JsonMap>,
    pub(super) server_tools: Vec<Tool>,
    /// The events before the first one of the agent.
    opening: Vec<Event>,
    /// The id of the conversation at the model service.
    service_id: ServiceId,
    /// Events that wait until the store has the questions in them.
    held: Vec<Event>,
    /// The ids of the calls that the agent showed in this run.
    calls: HashSet<String>,
}

#[derive(Clone, Default)]
struct ServiceId(Arc<Mutex<Option<String>>>);

impl ServiceId {
    fn get(&self) -> Option<String> {
        let id = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        id.clone()
    }

    fn see(&self, update: &ChatResponseUpdate) {
        if let Some(new) = &update.conversation_id {
            let mut id = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            id.get_or_insert_with(|| new.clone());
        }
    }

    /// The reader of an agent does not see the id of the conversation, so the answer of the model must tell it.
    ///
    /// With `needs_service` the service must keep the conversation, or the next run knows nothing.
    fn middleware(&self, needs_service: bool) -> MiddlewareSet {
        let id = self.clone();
        MiddlewareSet::new().with_chat(Watch(from_fn(move |context: &mut ChatContext, next| {
            let id = id.clone();
            Box::pin(async move {
                if needs_service && context.request.options.store == Some(false) {
                    let text = "A conversation at the model service requires provider storage, but the option `store` is false.";
                    return Err(Halt::Fail(Error::new(ErrorKind::InvalidValue, text)));
                }
                next.run(context).await?;
                context.change_reply(|reply| {
                    reply.convert(
                        move |update| {
                            id.see(&update);
                            update
                        },
                        |answer| answer,
                    )
                });
                Ok(())
            })
        })))
    }
}

pub(super) async fn run(work: Work, task: Task) -> Result<()> {
    let options = &work.agent.0.options;
    let agent = task.agent;
    let writer = EventWriter::new()
        .state_at_start(task.state.clone())
        .predict(options.predictions.iter().cloned())
        .confirm(options.confirms)
        .of_workflow(work.keeps_questions())
        .hide_text(options.has_structured_answer);
    let has_state = !options.state_schema.is_empty() && !task.state.is_empty();
    let mut opening: Vec<Event> = shared_state::rules_event(&options.predictions)
        .into_iter()
        .collect();
    opening.extend(has_state.then(|| writer.state_event()));
    opening.extend(task.kept_results.iter().filter_map(result_event));
    let service_id = ServiceId::default();
    let mut middleware = MiddlewareSet::new();
    // A workflow runs its agents itself, and it has no place for this middleware.
    if agent.own_state().is_none() {
        middleware.extend(task.permits.middleware());
        middleware.extend(service_id.middleware(work.agent.has_service()));
    }
    let mut live = Live {
        writer,
        session: task.session,
        permits: task.permits,
        before: task.before,
        questions: task.questions,
        server_tools: task.server_tools,
        opening,
        service_id,
        held: Vec::new(),
        calls: HashSet::new(),
        work,
    };
    if live.work.has_thread_id && live.work.has_run_id {
        live.open(None).await;
    }
    let facts = live.work.facts(&task.facts, task.state);
    let request = RunRequest {
        input: task.messages,
        session: Some(live.session.session.clone()),
        options: ChatOptions {
            tools: task.tools,
            ..ChatOptions::default()
        },
        values: run_values(task.context.values, facts, live.work.has_thread_id),
        middleware,
        stop: task.stop,
        ..RunRequest::default()
    };
    match live.follow(agent.respond(request)).await {
        Ok(answer) => finish::run(live, &answer).await,
        Err(_) if live.permits.is_disabled() => {
            live.permits.release(false);
            if !task.closed.is_empty() {
                live.work
                    .snapshots
                    .clear_interrupts(Some(&task.closed))
                    .await;
            }
            live.work
                .refuse(DISABLED, "APPROVAL_INVOCATION_DISABLED")
                .await;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

impl Live {
    /// The first events. Ids that the client did not give come from the model service, except when the client must not know them.
    async fn open(&mut self, first: Option<&AgentResponseUpdate>) {
        if self.work.is_started {
            return;
        }
        if !self.work.has_thread_id
            && !self.work.agent.hides_service_id()
            && let Some(id) = self.service_id.get()
        {
            self.work.snapshots.set_thread(id.as_str());
            self.work.thread_id = id;
        }
        if !self.work.has_run_id
            && let Some(id) = first.and_then(|update| update.response_id.as_ref())
        {
            self.work.run_id.clone_from(id);
        }
        self.work.start().await;
        let opening = std::mem::take(&mut self.opening);
        self.work.send_all(opening).await;
    }

    async fn follow(
        &mut self,
        mut stream: agent_framework_core::AgentStream,
    ) -> Result<AgentResponse> {
        let (mut is_silent, mut has_usage) = (true, false);
        while let Some(update) = stream.next().await {
            let update = update?;
            is_silent &= !update.has_answer();
            has_usage |= !update.contents.is_empty();
            for raw in update.raw.all::<ChatResponseUpdate>() {
                self.service_id.see(raw);
            }
            self.open(Some(&update)).await;
            self.show(&update).await;
        }
        // The session is complete only after the end of the agent.
        let answer = stream.finish().await?;
        if is_silent {
            // An agent can also say everything only at its end.
            for mut update in answer.to_updates() {
                update
                    .contents
                    .retain(|content| !has_usage || content.as_usage().is_none());
                self.open(Some(&update)).await;
                self.show(&update).await;
            }
        }
        self.open(None).await;
        if self.writer.is_waiting() && self.work.has_safe_points() {
            self.save_safe_point().await;
        } else {
            self.work.keep_approvals(&self.session);
        }
        let held = std::mem::take(&mut self.held);
        self.work.send_all(held).await;
        Ok(answer)
    }

    async fn show(&mut self, update: &AgentResponseUpdate) {
        let mut events = Vec::new();
        let was_waiting = self.writer.is_waiting();
        if !was_waiting && self.writer.message_id().is_none() && has_only_calls(&update.contents) {
            events.push(self.writer.open_message());
        }
        let mut is_safe = false;
        for content in &update.contents {
            match &content.kind {
                ContentKind::ApprovalRequest(_) => {
                    is_safe = true;
                    self.ask(content);
                    events.extend(self.writer.write(content));
                }
                // After a question the run is over. Other contents would be a part of the next answer.
                _ if was_waiting => {}
                ContentKind::FunctionResult(_) => {
                    is_safe = true;
                    self.write_result(content, &mut events);
                }
                ContentKind::McpResult(_) => {
                    is_safe = true;
                    events.extend(self.writer.write(content));
                }
                ContentKind::FunctionCall(call) => {
                    self.calls.extend(call.id.clone());
                    self.calls.insert(call.call_id.clone());
                    events.extend(self.writer.write(content));
                }
                _ => events.extend(self.writer.write(content)),
            }
        }
        if self.writer.is_waiting() {
            // A question must be in the store before a person can answer it. The agent ends now, and then it goes out.
            self.held.append(&mut events);
            return;
        }
        if is_safe {
            if self.work.has_safe_points() {
                self.save_safe_point().await;
            } else {
                self.work.keep_approvals(&self.session);
            }
        }
        self.work.send_all(events).await;
    }

    fn write_result(&mut self, content: &Content, events: &mut Vec<Event>) {
        let response = self.permits.response_to(content);
        let settled = self.permits.settle(content);
        if settled.is_none() && self.is_from_before(content) {
            self.permits.keep_beside(content);
        }
        if let (Some(Settled::Approved(_)), Some(response)) = (settled, response) {
            let call = response
                .as_approval_response()
                .and_then(|response| response.function_call.as_deref())
                .and_then(Content::as_function_call);
            let changes = call.map_or_default(|call| self.writer.changes_of(call));
            if !changes.is_empty() {
                self.writer.change_state(changes);
                events.push(self.writer.state_event());
            }
        }
        let written = self.writer.write(content).into_iter();
        if settled == Some(Settled::Refused) {
            // The person knows that they said no.
            events.extend(
                written.filter(|event| !matches!(event.kind, EventKind::ToolCallResult { .. })),
            );
        } else {
            events.extend(written);
        }
    }

    /// Did an earlier run ask for the call of this result?
    fn is_from_before(&self, content: &Content) -> bool {
        let id = content
            .as_function_result()
            .map(|result| result.id.as_ref().unwrap_or(&result.call_id));
        id.is_some_and(|id| !self.calls.contains(id))
    }

    /// Writes a question of the agent into the store. Only then an answer can count.
    fn ask(&self, content: &Content) {
        let Some(request) = content.as_approval_request() else {
            return;
        };
        let Some(call) = request.function_call.as_function_call() else {
            return;
        };
        let arguments = canonical(&call.arguments_map());
        if is_replacement(content)
            && self
                .permits
                .ask_again(call.id.as_deref(), &request.id, &arguments)
        {
            return;
        }
        let Some(id) = interrupt_id(content, request)
            .filter(|_| !request.id.is_empty() && !call.name.is_empty())
        else {
            tracing::warn!(
                "an approval request without an id or without a function cannot be answered"
            );
            return;
        };
        let call_id = if call.call_id.is_empty() {
            &id
        } else {
            &call.call_id
        };
        let mut question = NewApproval::new(
            self.owner_of(&request.function_call),
            self.work.thread.clone(),
            &id,
            call_id,
            &call.name,
            &arguments,
        );
        let forced = content.forced_arguments().map(str::to_owned);
        question.forced_arguments = forced.collect();
        question.threads.extend(self.service_thread());
        question.occurrence_id.clone_from(&call.id);
        question.request_id = Some(request.id.clone());
        question.siblings = record::siblings(&self.session.session, &request.id);
        question.server_label = server_label(&request.function_call);
        if let Err(error) = self.work.agent.0.approvals.ask(question) {
            tracing::error!(error = %log_text(&error), "an approval request was not kept; nobody can answer it");
        }
    }

    /// The same thread under the id of the model service. A client without an id comes back with this one.
    fn service_thread(&self) -> Option<ApprovalThread> {
        let id = self.service_id.get()?;
        if self.work.agent.hides_service_id() {
            return None;
        }
        let thread = ApprovalThread::new(self.work.approval_scope.as_deref(), &id).ok()?;
        (thread != self.work.thread).then_some(thread)
    }

    fn owner_of(&self, call: &Content) -> ApprovalOwner {
        if is_hosted(call) {
            return ApprovalOwner::Hosted;
        }
        let name = call
            .as_function_call()
            .map_or("", |call| call.name.as_str());
        if self
            .server_tools
            .iter()
            .any(|tool| tool.name() == name && runs_here(tool))
        {
            ApprovalOwner::Local
        } else if self.work.keeps_questions() || self.session.session.contains(keys::APPROVALS) {
            ApprovalOwner::Deferred
        } else {
            ApprovalOwner::Unavailable
        }
    }

    /// The conversation until now, without anything that can still change.
    async fn save_safe_point(&self) {
        let messages = self.writer.safe_messages(self.before.clone());
        self.save(messages).await;
    }

    pub(super) async fn save(&self, messages: Vec<JsonMap>) {
        let questions = join_questions(&self.questions, self.writer.interrupts());
        let state = self.writer.state();
        self.work
            .save(&self.session, messages, state, questions)
            .await;
    }

    /// Replaces the answers of the person with the results of their calls.
    pub(super) fn clean_before(&mut self, answer: &AgentResponse) {
        let contents = answer.messages.iter().flat_map(|message| &message.contents);
        let results: Vec<Content> = contents
            .filter(|content| content.as_function_result().is_some())
            .cloned()
            .collect();
        // Only the answers change. The results themselves come from the writer.
        replace_answers(&mut self.before, &results);
        put_results(&mut self.before, &[]);
    }
}

fn has_only_calls(contents: &[Content]) -> bool {
    let has_text = |content: &Content| content.as_text().is_some_and(|text| !text.is_empty());
    contents
        .iter()
        .any(|content| content.as_function_call().is_some())
        && !contents.iter().any(has_text)
}

fn server_label(call: &Content) -> Option<String> {
    let label = call
        .additional_properties
        .get("server_label")
        .and_then(Value::as_str);
    let label = label.filter(|label| !label.is_empty()).map(str::to_owned);
    label.or_else(|| {
        let call = call.as_function_call().filter(|call| call.hosted)?;
        Some(
            call.server_name
                .clone()
                .unwrap_or_else(|| "hosted".to_owned()),
        )
    })
}
