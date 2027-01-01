//! Workflows of a server, with a saved state for each conversation.

use std::fmt;
use std::sync::Arc;

use agent_framework_agent::SessionKey;
use agent_framework_core::telemetry::{error_name, features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, StopToken};
use agent_framework_workflows::{
    CheckpointStorage, InMemoryCheckpointStorage, Workflow, WorkflowEvent, WorkflowResult,
    WorkflowRun, latest_checkpoint,
};
use futures_util::Stream;
use tokio::sync::OnceCell;

use crate::shelf::owner_of;
use crate::state::{id_of, unless_stopped};
use crate::{Owner, Shelf, ShelfLimits, TurnGuard, Turns};

#[cfg(test)]
mod tests;

type Factory = Box<dyn Fn() -> BoxFuture<'static, Result<Workflow>> + Send + Sync>;

/// The most bytes of the checkpoints in memory, for all conversations together.
const MOST_BYTES: usize = 1024 * 1024 * 1024;

/// Gives the storage with this id.
type Place = dyn Fn(&str) -> Arc<dyn CheckpointStorage> + Send + Sync;

/// A workflow of a server, and the checkpoints of its conversations. A clone is the same state.
///
/// Each turn gets a new workflow and the last checkpoint of its conversation, so no turn sees anything of another person. Like
/// [`AgentState`](crate::AgentState) it has no route and knows no protocol:
///
/// ```
/// use agent_framework_core::StopToken;
/// use agent_framework_core::types::Result;
/// use agent_framework_hosting::{Owner, WorkflowState};
///
/// async fn answer(state: &WorkflowState, user: &str, chat: &str, text: String) -> Result<Vec<String>> {
///     let key = state.key(&Owner::new(user)?, chat)?;
///     let turn = state.open(&key, &StopToken::new()).await?;
///     let result = turn.run(|workflow| workflow.run(text)).await?;
///     Ok(result.outputs())
/// }
/// ```
#[derive(Clone)]
pub struct WorkflowState(Arc<Inner>);

struct Inner {
    name: Arc<str>,
    make: Arc<Factory>,
    /// A workflow that never runs. It shows whether the factory gives the same executors or agents again.
    first: OnceCell<Workflow>,
    places: Places,
    turns: Turns<SessionKey>,
}

/// Where the checkpoints of a conversation are.
enum Places {
    Memory(Box<Memory>),
    Own(Box<Place>),
}

struct Memory {
    shelf: Shelf<SessionKey, Arc<InMemoryCheckpointStorage>>,
    /// The most bytes of the checkpoints of all conversations together.
    most: usize,
}

impl fmt::Debug for WorkflowState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowState")
            .field("name", &self.0.name)
            .finish_non_exhaustive()
    }
}

impl WorkflowState {
    /// The state of the workflow that this function builds. The name is a part of the keys of its conversations.
    ///
    /// The function runs for each turn, and one time more at the start. It must build all executors again, because an executor keeps
    /// values between its runs. The same executor in two workflows is refused. It can use one agent for all of them, but not one
    /// that remembers something itself, see [`Agent::state_ids`](agent_framework_core::Agent::state_ids): it is refused too. The
    /// workflow needs a name, else nobody finds its checkpoints again.
    ///
    /// The checkpoints stay in memory, for the 1000 conversations that were used last. A person with
    /// many of them loses the own old ones, and not the ones of others. All checkpoints together have at most 1 GiB, and above it the
    /// person with the most bytes loses the oldest conversation. One that is larger than this alone is forgotten at the end of its turn,
    /// with a warning in the log. See [`checkpoints`](Self::checkpoints).
    ///
    /// A conversation is never forgotten while its turn is open. So there can be more than 1000, at most one more for each open turn.
    /// The next new conversation after these turns removes the ones too many. The server must limit how many turns are open.
    pub fn new<F>(name: impl Into<Arc<str>>, make: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<Workflow>> + Send + 'static,
    {
        Self::within(MOST_BYTES, name.into(), Box::new(move || Box::pin(make())))
    }

    fn within(most: usize, name: Arc<str>, make: Factory) -> Self {
        let limits = ShelfLimits {
            idle: None,
            ..ShelfLimits::default()
        };
        Self(Arc::new(Inner {
            name,
            make: Arc::new(make),
            first: OnceCell::new(),
            places: Places::Memory(Box::new(Memory {
                shelf: Shelf::new(limits)
                    .shared_by(owner_of)
                    .keeping(|storage: &Arc<InMemoryCheckpointStorage>| {
                        Arc::strong_count(storage) > 1
                    })
                    .weighing(most, |storage| storage.bytes()),
                most,
            })),
            turns: Turns::default(),
        }))
    }

    /// Keeps the checkpoints here, for conversations that must live longer than the process.
    ///
    /// The function gets an id that is different for each conversation of each person, and gives a storage with nothing else in it, for
    /// example a folder with this name. Only the newest checkpoint of a conversation stays there.
    #[must_use]
    pub fn checkpoints(
        self,
        place: impl Fn(&str) -> Arc<dyn CheckpointStorage> + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(Inner {
            name: Arc::clone(&self.0.name),
            make: Arc::clone(&self.0.make),
            first: OnceCell::new(),
            places: Places::Own(Box::new(place)),
            turns: Turns::default(),
        }))
    }

    /// The name of the workflow in the keys.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.name
    }

    /// The key of a conversation of this owner with this workflow.
    ///
    /// # Errors
    ///
    /// The id is empty, or the workflow has a blank name.
    pub fn key(&self, owner: &Owner, session_id: &str) -> Result<SessionKey> {
        let key = SessionKey::new(session_id)?;
        key.with("workflow", &*self.0.name)?
            .with("user", owner.as_str())
    }

    /// A new workflow without any state.
    ///
    /// # Errors
    ///
    /// The function of the program failed, it gave an executor or a memory again, or the workflow has no name.
    pub async fn workflow(&self) -> Result<Workflow> {
        mark_feature_used(features::HOSTING);
        let first = self.0.first.get_or_try_init(|| (self.0.make)()).await?;
        let new = (self.0.make)().await?;
        let problem = if new.given_name().is_none() {
            "A workflow of a server needs a name: use `WorkflowBuilder::name`."
        } else if shares(first, &new) {
            "The workflow has an executor of an earlier one, or an agent that remembers something itself. So two people would share its \
             state. Build all executors and such agents again."
        } else {
            return Ok(new);
        };
        // The caller learns nothing about it, so the author reads it here.
        // Safe in a log: `problem` is one of the texts above.
        tracing::error!("{problem}");
        Err(Error::new(ErrorKind::InvalidValue, problem))
    }

    fn place(&self, key: &SessionKey) -> Result<Arc<dyn CheckpointStorage>> {
        let shelf = match &self.0.places {
            Places::Own(place) => return Ok(place(&id_of(key)?)),
            Places::Memory(memory) => &memory.shelf,
        };
        // The turn of the conversation is here already, so nobody else makes the same storage.
        let storage = shelf.get(key).unwrap_or_else(|| {
            let new = Arc::new(InMemoryCheckpointStorage::default());
            shelf.put(key.clone(), Arc::clone(&new));
            new
        });
        Ok(storage)
    }

    /// Opens a conversation for a turn, with its last checkpoint. The next turn with the same key waits until this one is dropped.
    ///
    /// When the last turn was stopped in the middle, its work is finished first: see [`OpenWorkflow::earlier`]. When this work fails,
    /// the conversation goes back to the state before that turn.
    ///
    /// # Errors
    ///
    /// The workflow cannot be built, its graph is another one than before, the storage failed, or somebody stopped the turn.
    pub async fn open(&self, key: &SessionKey, stop: &StopToken) -> Result<OpenWorkflow> {
        let work = async {
            let turn = self.0.turns.wait(key).await;
            self.resume(key, self.place(key)?, turn, stop).await
        };
        unless_stopped(stop, work).await
    }

    async fn resume(
        &self,
        key: &SessionKey,
        storage: Arc<dyn CheckpointStorage>,
        turn: TurnGuard,
        stop: &StopToken,
    ) -> Result<OpenWorkflow> {
        let mut has_failed = false;
        loop {
            let workflow = self.workflow().await?;
            let all = storage.list(workflow.name()).await?;
            let old: Vec<String> = all.iter().map(|one| one.checkpoint_id.clone()).collect();
            let head = latest_checkpoint(all);
            let is_unfinished = head.as_ref().is_some_and(|head| !head.messages.is_empty());
            let mut earlier = None;
            if let Some(head) = head {
                let run = workflow.resume().checkpoint(head.checkpoint_id);
                let end = run.storage(Arc::clone(&storage)).stop(stop).await;
                match end {
                    Ok(result) => earlier = is_unfinished.then_some(result),
                    Err(error)
                        if is_unfinished
                            && !has_failed
                            && !stop.is_stopped()
                            && is_of_executor(&error) =>
                    {
                        let kind = error_name(&error);
                        tracing::warn!(kind, "the rest of a stopped turn failed and is left out");
                        remove_unfinished(&*storage, workflow.name()).await?;
                        has_failed = true;
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            }
            let last = workflow.last_checkpoint_id();
            for id in old.iter().filter(|id| Some(*id) != last.as_ref()) {
                storage.delete(id).await?;
            }
            return Ok(OpenWorkflow {
                workflow,
                storage,
                earlier,
                stop: stop.clone(),
                state: self.clone(),
                key: key.clone(),
                _turn: turn,
            });
        }
    }

    /// Deletes all checkpoints of a conversation. It waits for a turn that works in it.
    ///
    /// # Errors
    ///
    /// The storage or the function of the program failed.
    pub async fn delete(&self, key: &SessionKey) -> Result<()> {
        let _turn = self.0.turns.wait(key).await;
        let storage = self.place(key)?;
        for id in storage.list_ids(self.workflow().await?.name()).await? {
            storage.delete(&id).await?;
        }
        if let Places::Memory(memory) = &self.0.places {
            memory.shelf.remove(key);
        }
        Ok(())
    }
}

/// True when both use the same memory: an executor, or an agent that remembers something itself.
fn shares(one: &Workflow, other: &Workflow) -> bool {
    let known = one.state_ids();
    other
        .state_ids()
        .iter()
        .any(|memory| known.contains(memory))
}

/// Whether the work failed, and not the storage or somebody who stopped it.
fn is_of_executor(error: &Error) -> bool {
    !matches!(
        error.kind(),
        ErrorKind::WorkflowCheckpoint | ErrorKind::Storage | ErrorKind::Cancelled
    )
}

/// Removes the checkpoints in the middle of a turn. The state at the end of the turn before stays.
async fn remove_unfinished(storage: &dyn CheckpointStorage, name: &str) -> Result<()> {
    for one in storage.list(name).await? {
        if !one.messages.is_empty() {
            storage.delete(&one.checkpoint_id).await?;
        }
    }
    Ok(())
}

/// One turn of a conversation with a workflow. Other turns with the same key wait until it is dropped.
#[must_use = "the next turn of this workflow starts when this value is dropped"]
pub struct OpenWorkflow {
    workflow: Workflow,
    storage: Arc<dyn CheckpointStorage>,
    earlier: Option<WorkflowResult>,
    stop: StopToken,
    state: WorkflowState,
    key: SessionKey,
    _turn: TurnGuard,
}

impl Drop for OpenWorkflow {
    /// The end is a use too. Else the conversation with the longest turn is the first one that the next new conversation pushes out.
    fn drop(&mut self) {
        let Places::Memory(memory) = &self.state.0.places else {
            return;
        };
        let bytes = memory.shelf.get(&self.key).map_or(0, |one| one.bytes());
        if bytes > memory.most {
            tracing::warn!(
                bytes,
                "the checkpoints of a conversation are too large and are not kept"
            );
            memory.shelf.remove(&self.key);
        } else {
            memory.shelf.weigh_again(&self.key);
        }
    }
}

impl fmt::Debug for OpenWorkflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OpenWorkflow")
    }
}

impl OpenWorkflow {
    /// The workflow. [`Workflow::open_requests`] has the questions that wait for an answer of this person.
    #[must_use]
    pub fn workflow(&self) -> &Workflow {
        &self.workflow
    }

    /// What the last turn still had to do when it was stopped.
    #[must_use]
    pub fn earlier(&self) -> Option<&WorkflowResult> {
        self.earlier.as_ref()
    }

    /// Runs the workflow: `turn.run(|workflow| workflow.run(text))`, or `workflow.resume().answer(id, answer)` for an open question. The
    /// turn adds the storage and the stop token.
    ///
    /// A dropped call stops the run, and the next turn goes on after the last finished round. After a failed run the conversation is as
    /// before it, and an answered question is open again. In both cases a tool that ran in the lost round can run again.
    ///
    /// # Errors
    ///
    /// The workflow cannot take the input or the answer, or an executor failed.
    pub async fn run(
        &self,
        begin: impl FnOnce(&Workflow) -> WorkflowRun,
    ) -> Result<WorkflowResult> {
        let end = self.begin(begin).await;
        self.after(end.as_ref().err()).await;
        end
    }

    fn begin(&self, begin: impl FnOnce(&Workflow) -> WorkflowRun) -> WorkflowRun {
        let run = begin(&self.workflow).storage(Arc::clone(&self.storage));
        run.stop(&self.stop)
    }

    /// The same as [`run`](Self::run), with each event at once. After a failure the last item is the error.
    pub fn stream(
        self,
        begin: impl FnOnce(&Workflow) -> WorkflowRun,
    ) -> impl Stream<Item = Result<WorkflowEvent>> + Send {
        let events = self.begin(begin).stream();
        // A dropped stream drops the run first, and only then lets the next turn in.
        futures_util::stream::unfold((Some(events), self), async |(events, turn)| {
            let mut events = events?;
            let event = events.next().await?;
            let error = event.as_ref().err();
            turn.after(error).await;
            let rest = error.is_none().then_some(events);
            Some((event, (rest, turn)))
        })
    }

    async fn after(&self, error: Option<&Error>) {
        if !error.is_some_and(is_of_executor) || self.stop.is_stopped() {
            return;
        }
        let removed = remove_unfinished(&*self.storage, self.workflow.name()).await;
        if let Err(error) = removed {
            let kind = error_name(&error);
            tracing::warn!(kind, "the checkpoints of a failed turn were not deleted");
        }
    }
}
