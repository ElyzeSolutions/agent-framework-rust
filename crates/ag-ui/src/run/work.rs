//! What all parts of one run share.

use std::collections::BTreeSet;

use agent_framework_core::Emitter;
use agent_framework_core::types::JsonMap;

use super::record;
use super::session::RunSession;
use super::{AgUiAgent, RunFacts};
use crate::approvals::ApprovalThread;
use crate::emit::{ScreenResult, run_finished};
use crate::ids::new_id;
use crate::messages::{MAX_HOST_HISTORY_BYTES, stored_form, within_limit};
use crate::protocol::{Event, EventKind, RunInput};
use crate::resume::ResumeProblem;
use crate::snapshots::{ThreadSession, ThreadSnapshot, question_id, run_started};

/// One run: who asked, and where its parts are kept.
pub(super) struct Work {
    pub(super) agent: AgUiAgent,
    pub(super) out: Emitter<Event>,
    pub(super) run_id: String,
    pub(super) thread_id: String,
    /// Did the client give the ids? Then nobody changes them.
    pub(super) has_run_id: bool,
    pub(super) has_thread_id: bool,
    pub(super) approval_scope: Option<String>,
    /// The approvals of the thread under the id of the request.
    pub(super) thread: ApprovalThread,
    pub(super) snapshots: ThreadSession,
    pub(super) is_started: bool,
}

impl Work {
    pub(super) async fn send(&self, event: Event) {
        self.out.send(event).await;
    }

    pub(super) async fn send_all(&self, events: impl IntoIterator<Item = Event>) {
        for event in events {
            self.send(event).await;
        }
    }

    /// The first event. A second call does nothing.
    pub(super) async fn start(&mut self) {
        if !std::mem::replace(&mut self.is_started, true) {
            self.send(run_started(&self.run_id, &self.thread_id)).await;
        }
    }

    /// The last event. The person gets these questions.
    pub(super) async fn finish(&mut self, interrupts: &[JsonMap]) {
        self.start().await;
        self.send(run_finished(&self.run_id, &self.thread_id, interrupts))
            .await;
    }

    /// The last event of a run that cannot work.
    pub(super) async fn refuse(&mut self, message: impl Into<String>, code: &str) {
        self.start().await;
        let error = EventKind::RunError {
            message: message.into(),
            code: Some(code.to_owned()),
        };
        self.send(error.into()).await;
    }

    pub(super) async fn refuse_answer(&mut self, problem: ResumeProblem) {
        self.refuse(problem.message, problem.code).await;
    }

    /// What the tools of the agent can read about the run.
    pub(super) fn facts(&self, input: &RunInput, state: JsonMap) -> RunFacts {
        RunFacts {
            thread_id: self.thread_id.clone(),
            run_id: self.run_id.clone(),
            forwarded_props: input.forwarded_props.clone(),
            context: input.context.clone().unwrap_or_default(),
            state,
        }
    }

    /// Does the agent keep its questions itself, as a workflow does? Then its answers have the ids of its own requests.
    pub(super) fn keeps_questions(&self) -> bool {
        self.agent.0.agent.own_state().is_some()
    }

    /// Does the client or the snapshot store have the conversation? With a model service, only the end of a run is a safe point.
    pub(super) fn has_safe_points(&self) -> bool {
        self.snapshots.is_enabled() && !self.agent.has_service()
    }

    /// Keeps the approvals of the session. They must be there before anybody sees a question.
    pub(super) fn keep_approvals(&self, session: &RunSession) {
        record::keep(&session.session, &self.agent.0.approvals, &self.thread);
    }

    /// Keeps the conversation, and the approvals with it.
    pub(super) async fn save(
        &self,
        session: &RunSession,
        messages: Vec<JsonMap>,
        state: &JsonMap,
        interrupts: Vec<JsonMap>,
    ) {
        self.keep_approvals(session);
        if !self.snapshots.is_enabled() {
            return;
        }
        let snapshot = ThreadSnapshot {
            messages: within_limit(stored_form(messages), MAX_HOST_HISTORY_BYTES),
            state: Some(state.clone()).filter(|state| !state.is_empty()),
            interrupt: Some(interrupts).filter(|open| !open.is_empty()),
            session_state: session.continuation(),
        };
        self.snapshots.save(snapshot).await;
    }
}

/// The open questions of the thread: the stored ones, and the new ones in their place when the id is the same.
pub(super) fn join_questions(stored: &[JsonMap], new: &[JsonMap]) -> Vec<JsonMap> {
    let ids: BTreeSet<String> = new.iter().filter_map(question_id).collect();
    let is_old = |question: &&JsonMap| !question_id(question).is_some_and(|id| ids.contains(&id));
    stored.iter().filter(is_old).chain(new).cloned().collect()
}

/// The result of a call as a message for the store.
pub(super) fn result_message(result: &agent_framework_core::types::Content) -> Option<JsonMap> {
    let call_id = &result.as_function_result()?.call_id;
    Some(ScreenResult::of(result, call_id).message(&new_id()))
}

/// The result of a call as an event for the screen.
pub(super) fn result_event(result: &agent_framework_core::types::Content) -> Option<Event> {
    let call_id = &result.as_function_result()?.call_id;
    Some(ScreenResult::of(result, call_id).event(&new_id()))
}

/// Opens the stored conversation, and forgets questions that have an end.
pub(super) async fn open_thread(
    snapshots: &mut ThreadSession,
    approvals: &crate::ApprovalStore,
    thread: &ApprovalThread,
) {
    let asked = super::history::approval_questions(snapshots.stored());
    let asked: Vec<String> = asked.into_iter().collect();
    let over: BTreeSet<String> = approvals
        .compare(thread, &asked)
        .into_iter()
        .filter(crate::QuestionState::is_over)
        .map(|question| question.interrupt_id)
        .collect();
    if !over.is_empty() {
        snapshots.clear_interrupts(Some(&over)).await;
    }
}
