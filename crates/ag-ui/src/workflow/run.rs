//! One request for a workflow: who may ask what, and what the workflow gets.
//!
//! Nothing of the workflow runs here. A request that does not fit leaves the workflow and the questions as they are.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Message, Result};
use agent_framework_core::{Emitter, StopToken};
use agent_framework_workflows::{DataValue, RequestInfo, WorkflowCheckpoint};
use serde_json::Value;

use super::owned::{Asker, OwnedCheckpoints};
use super::replies::{only_new, said_in};
use super::responses::{has_answer, read_all};
use super::served::{Thread, Turn};
use super::turn::{self, Task, Work};
use super::{AgUiWorkflow, NOT_FOUND, WorkflowWriter};
use crate::ids::new_id;
use crate::json::first_text;
use crate::messages::{Sourced, clean_sent, read_messages, remove_duplicates};
use crate::ownership::{self, Refused};
use crate::protocol::{Event, RunInput};
use crate::resume::{ResumeCodes, ResumeProblem, check_answers, read_answers};
use crate::run::{RequestFacts, RunFacts, run_values, without_decisions};
use crate::snapshots::{SnapshotBuilder, ThreadSession, extend_history};

const CODES: ResumeCodes = ResumeCodes {
    required: "WORKFLOW_RESUME_REQUIRED",
    invalid: "WORKFLOW_RESUME_INVALID",
    unknown: NOT_FOUND,
    missing: "WORKFLOW_RESUME_MISSING_INTERRUPT",
};

/// Why a request stops before the workflow.
enum Halt {
    /// The client gets the reason.
    Refused(ResumeProblem),
    /// The program is not set up well, or a store failed.
    Failed(Error),
}

impl From<Error> for Halt {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

impl From<ResumeProblem> for Halt {
    fn from(problem: ResumeProblem) -> Self {
        Self::Refused(problem)
    }
}

impl From<Refused> for Halt {
    fn from(refused: Refused) -> Self {
        refuse(refused.message, refused.code)
    }
}

fn refuse(message: impl Into<String>, code: &'static str) -> Halt {
    Halt::Refused(ResumeProblem {
        message: message.into(),
        code,
    })
}

/// The same text for a question of somebody else and for no question. So nobody can find out what others were asked.
fn nothing_here() -> Halt {
    refuse(
        "No pending interrupt found for this AG-UI thread.",
        NOT_FOUND,
    )
}

pub(super) async fn run(
    source: AgUiWorkflow,
    input: RunInput,
    context: RequestFacts,
    out: Emitter<Event>,
    stop: StopToken,
) -> Result<()> {
    let given = |id: &Option<String>| id.clone().filter(|id| !id.is_empty());
    let given_thread = given(&input.thread_id);
    let thread_id = given_thread.clone().unwrap_or_else(new_id);
    let run_id = given(&input.run_id).unwrap_or_else(new_id);
    let scope = context.scope.as_deref();
    let snapshots = ThreadSession::open(source.snapshots.clone(), scope, &thread_id).await?;
    let mut work = Work {
        out,
        writer: WorkflowWriter::new(run_id.as_str(), thread_id.as_str()),
        thread: Thread {
            scope: context.scope.clone(),
            id: thread_id,
        },
        run_id,
        snapshots,
        builder: None,
        end: None,
    };
    // The key of the snapshot has the scope. So this needs no workflow, and nobody becomes its owner.
    if work.snapshots.is_enabled() && input.is_replay(true) {
        let events = work.snapshots.replay(&work.run_id)?;
        work.send_all(events).await;
        return Ok(());
    }
    let request = Request {
        source: &source,
        given_thread,
        checkpoint_id: checkpoint_id(&input),
        answers: input.answers(),
        input,
        context,
        stop,
    };
    match request.prepare(&mut work).await {
        Ok(task) => turn::run(work, task).await,
        Err(Halt::Refused(problem)) => {
            work.refuse(problem).await;
            Ok(())
        }
        Err(Halt::Failed(error)) => Err(error),
    }
}

/// The checkpoint that the client goes on from.
fn checkpoint_id(input: &RunInput) -> Option<String> {
    let props = input.forwarded_props.as_ref()?;
    first_text(props, &["checkpoint_id", "checkpointId"])
}

struct Request<'a> {
    source: &'a AgUiWorkflow,
    /// The id of the thread from the client.
    given_thread: Option<String>,
    checkpoint_id: Option<String>,
    /// The answers in their place in the request, not those in messages.
    answers: Option<Value>,
    input: RunInput,
    context: RequestFacts,
    stop: StopToken,
}

/// The messages of the request.
struct Read {
    /// For the workflow.
    messages: Vec<Message>,
    /// For the stored conversation.
    shown: Vec<JsonMap>,
}

/// What the client says about the open questions.
#[derive(Default)]
struct Decided {
    answers: Vec<(String, DataValue)>,
    cancelled: BTreeSet<String>,
    /// The last run was cut, and maybe nobody saw its questions. So they go out again.
    asks_again: bool,
}

impl Request<'_> {
    async fn prepare(mut self, work: &mut Work) -> Result<Task, Halt> {
        clean_sent(&mut self.input.messages, self.source.trusts_instructions);
        if self.source.is_per_thread()
            && self.checkpoint_id.is_none()
            && self.given_thread.is_none()
            && self.has_answers()?
        {
            // The thread is new, so nobody asked anything in it.
            return Err(nothing_here());
        }
        // An error and no wait: each waiting request would hold its place here, and nothing limits how many come.
        let served = self.source.served(&work.thread)?.ok_or_else(|| {
            refuse(
                "Too many workflows of this caller work at the same time. Send this request again later.",
                "WORKFLOW_BUSY",
            )
        })?;
        let turn = served.take().ok_or_else(|| {
            refuse(
                "The workflow works on another request. Send this one again later.",
                "WORKFLOW_BUSY",
            )
        })?;
        let storage = self.storage(&turn, work);
        let checkpoint = self.checkpoint(storage.as_deref()).await?;
        self.check_owner(&turn, work, checkpoint.is_some())?;
        ownership::claim(
            turn.workflow().name(),
            turn.workflow(),
            self.context.scope.as_deref(),
        )?;

        let read = self.read(&work.snapshots)?;
        let state = work
            .snapshots
            .state(self.input.state.as_ref(), Some(&self.context.default_state));
        if work.snapshots.is_enabled() {
            let mut builder = SnapshotBuilder::new(self.stored_part(&work.snapshots, read.shown)?)?;
            if !state.is_empty() {
                builder = builder.state(state.clone());
            }
            work.builder = Some(builder);
        }
        let open = match (&checkpoint, &self.answers) {
            (Some(checkpoint), Some(_)) => checkpoint.pending_request_info_events.clone(),
            // The workflow comes back as it was. The questions of a cut run that nobody saw go away then.
            (Some(_), None) if turn.was_cut() => BTreeMap::new(),
            // Without a checkpoint they need an answer. With one, a load would throw them away.
            (_, _) => by_id(turn.workflow().open_requests()),
        };
        let asks_again = turn.was_cut() && self.answers.is_none() && !open.is_empty();
        let decided = if asks_again {
            Decided {
                asks_again,
                ..Decided::default()
            }
        } else {
            self.decide(&turn, &open)?
        };
        self.keep_words(work, &decided)?;
        Ok(self.task(work, turn, storage, read.messages, decided, state))
    }

    /// Does the request answer anything?
    fn has_answers(&self) -> Result<bool> {
        let named = self.answers.as_ref().map(read_answers);
        if named.is_some_and(|answers| !answers.is_empty()) {
            return Ok(true);
        }
        let sent = self.input.messages.iter().cloned();
        let mut sent: Vec<_> = sent.map(Sourced::sent).collect();
        Ok(has_answer(&read_messages(&mut sent)?))
    }

    fn storage(&self, turn: &Turn, work: &Work) -> Option<Arc<OwnedCheckpoints>> {
        let own = self.source.checkpoints.as_ref();
        let storage = own.or_else(|| turn.workflow().storage())?;
        let asker = Asker {
            scope: self.context.scope.clone(),
            thread_id: self.given_thread.clone(),
        };
        let storage = OwnedCheckpoints::new(Arc::clone(storage), asker, &work.thread.id);
        Some(Arc::new(storage))
    }

    /// Loads the checkpoint that the client names. One of somebody else is not there.
    async fn checkpoint(
        &self,
        storage: Option<&OwnedCheckpoints>,
    ) -> Result<Option<WorkflowCheckpoint>, Halt> {
        let Some(id) = &self.checkpoint_id else {
            return Ok(None);
        };
        let storage = storage.ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidValue,
                "Resuming from a checkpoint requires a checkpoint storage: give one to `AgUiWorkflow::checkpoints` or to the workflow.",
            )
        })?;
        match storage.find(id).await {
            Ok(Some(checkpoint)) => Ok(Some(checkpoint)),
            Ok(None) => Err(refuse(
                format!("No pending interrupt found for checkpointId '{id}'."),
                NOT_FOUND,
            )),
            Err(error) => {
                tracing::error!(error = %log_text(&error), "could not load a workflow checkpoint");
                Err(refuse(
                    format!("Could not load workflow checkpoint '{id}'."),
                    "WORKFLOW_CHECKPOINT_LOAD_FAILED",
                ))
            }
        }
    }

    /// Only the thread that got the open questions can go on, also with a new message. A checkpoint takes the place of these questions,
    /// so another thread cannot load its own one now. The answers are then for the checkpoint, and not for the open questions.
    fn check_owner(&self, turn: &Turn, work: &Work, has_checkpoint: bool) -> Result<(), Halt> {
        let is_nobody = self.context.scope.is_none() && self.given_thread.is_none();
        let open = turn.workflow().open_requests();
        let is_own = |id: &str| turn.owns(id, &work.thread, is_nobody);
        if !open.iter().all(|request| is_own(&request.request_id)) {
            if has_checkpoint && self.answers.is_none() {
                // The client can wait until the others have their answer. It does not learn whose questions these are.
                return Err(refuse(
                    "The workflow waits for an answer. It cannot go on from a checkpoint now.",
                    CODES.required,
                ));
            }
            return Err(nothing_here());
        }
        if is_nobody || has_checkpoint {
            return Ok(());
        }
        let answers = self.answers.iter().flat_map(read_answers);
        let is_open = |id: &str| open.iter().any(|request| request.request_id == id);
        for answer in answers {
            if !is_open(&answer.id) {
                return Err(unknown(&answer.id));
            }
        }
        Ok(())
    }

    /// Reads the messages. A new turn gets the stored conversation before them, and an answer only what the client sent.
    fn read(&self, snapshots: &ThreadSession) -> Result<Read> {
        let sent = self.input.messages.clone();
        let mut raw = match snapshots.stored() {
            Some(stored) if self.answers.is_none() => extend_history(
                stored.messages.clone(),
                sent,
                stored.interrupt.as_deref().unwrap_or_default(),
            )?,
            _ => sent.into_iter().map(Sourced::sent).collect(),
        };
        let shown = raw.iter().map(|read| read.message.clone()).collect();
        let messages = read_messages(&mut raw)?;
        let messages = remove_duplicates(without_decisions(messages, &BTreeSet::new()).messages);
        Ok(Read {
            messages: messages.into_iter().map(|read| read.message).collect(),
            shown,
        })
    }

    /// The conversation before the run, for the store. An answer comes often without the conversation, so the stored one goes before it.
    fn stored_part(&self, snapshots: &ThreadSession, shown: Vec<JsonMap>) -> Result<Vec<JsonMap>> {
        let is_short = self.answers.is_some() || (self.checkpoint_id.is_some() && shown.is_empty());
        let Some(stored) = snapshots.stored().filter(|_| is_short) else {
            return Ok(shown);
        };
        if shown.is_empty() {
            return Ok(snapshots.with_history(shown));
        }
        let open = stored.interrupt.as_deref().unwrap_or_default();
        let all = extend_history(stored.messages.clone(), shown, open)?;
        Ok(all.into_iter().map(|read| read.message).collect())
    }

    /// Compares the answers with the open questions, and gives each one the type that the executor waits for.
    ///
    /// Only the answers in their place in the request count. A result or a decision in a message can be an old one.
    fn decide(&self, turn: &Turn, open: &BTreeMap<String, RequestInfo>) -> Result<Decided, Halt> {
        let mut answers = BTreeMap::new();
        let mut cancelled = BTreeSet::new();
        if open.is_empty() {
            let named = self.answers.iter().flat_map(read_answers);
            let is_answer = |status: Option<&str>| status.is_none_or(|it| it == "resolved");
            let named = named.filter(|answer| is_answer(answer.status.as_deref()));
            answers.extend(named.map(|answer| (answer.id, answer.value)));
        } else {
            let ids = open.keys().cloned().collect();
            for answer in check_answers(self.answers.as_ref(), &ids, CODES)? {
                if answer.status == "cancelled" {
                    cancelled.insert(answer.interrupt_id);
                } else {
                    answers.insert(answer.interrupt_id, answer.payload);
                }
            }
        }
        Ok(Decided {
            answers: read_all(turn.workflow(), open, answers)?,
            cancelled,
            asks_again: false,
        })
    }

    /// Puts what the person said in the answers into the stored conversation.
    fn keep_words(&self, work: &mut Work, decided: &Decided) -> Result<()> {
        let Some(builder) = work.builder.as_mut().filter(|_| self.answers.is_some()) else {
            return Ok(());
        };
        let stored = work.snapshots.stored();
        let new = only_new(
            said_in(&decided.answers)?,
            builder.messages(),
            stored.map_or(&[], |stored| stored.messages.as_slice()),
            self.input.messages.clone(),
        )?;
        builder.extend(new);
        Ok(())
    }

    fn task(
        self,
        work: &Work,
        turn: Turn,
        storage: Option<Arc<OwnedCheckpoints>>,
        messages: Vec<Message>,
        decided: Decided,
        state: JsonMap,
    ) -> Task {
        let facts = RunFacts {
            thread_id: work.thread.id.clone(),
            run_id: work.run_id.clone(),
            forwarded_props: self.input.forwarded_props.clone(),
            context: self.input.context.unwrap_or_default(),
            state,
        };
        let has_thread_id = self.given_thread.is_some();
        Task {
            turn,
            storage,
            checkpoint_id: self.checkpoint_id,
            is_new_message: self.input.messages.last().is_some_and(is_of_person),
            messages,
            answers: decided.answers,
            cancelled: decided.cancelled,
            asks_again: decided.asks_again,
            forwarded_props: self.input.forwarded_props,
            values: run_values(self.context.values, facts, has_thread_id),
            stop: self.stop,
        }
    }
}

fn unknown(id: &str) -> Halt {
    refuse(
        format!("No pending interrupt found for resume interruptId '{id}'."),
        NOT_FOUND,
    )
}

fn is_of_person(message: &JsonMap) -> bool {
    message.get("role").is_some_and(|role| role == "user")
}

fn by_id(requests: Vec<RequestInfo>) -> BTreeMap<String, RequestInfo> {
    let with_id = |request: RequestInfo| (request.request_id.clone(), request);
    requests.into_iter().map(with_id).collect()
}
