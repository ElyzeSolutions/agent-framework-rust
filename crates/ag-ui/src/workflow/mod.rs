//! A workflow for a screen. It needs the feature `workflows`.
//!
//! - `served`: the instances of the workflow, and who got their questions. `owned`: checkpoints that know to whom they belong.
//! - `run`: one request, from the checks to the end. `turn`: the run of the workflow in it.
//! - `events`: from the events of the workflow to those of the protocol. `outputs` reads what the workflow gives out.
//! - `requests`: a question for a person. `responses`: the answer. `replies`: the answer as a message for the stored conversation.

mod events;
mod outputs;
mod owned;
mod replies;
mod requests;
mod responses;
mod run;
mod served;
mod turn;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::Result;
use agent_framework_core::{Clock, ResponseStream, StopToken, share};
use agent_framework_workflows::{CheckpointStorage, Workflow};

use crate::endpoint::EventSource;
use crate::ownership;
use crate::protocol::RunInput;
use crate::run::{EventStream, RequestFacts};
use crate::snapshots::SnapshotStore;

pub use events::WorkflowWriter;
pub use outputs::workflow_contents;
pub use requests::workflow_interrupt;
pub use responses::workflow_response;
use served::{Served, Thread, Threads};

/// The code when nobody asked what the client answers.
const NOT_FOUND: &str = "WORKFLOW_RESUME_NOT_FOUND";

/// A workflow for a screen that speaks AG-UI.
///
/// ```no_run
/// use agent_framework_ag_ui::{AgUiWorkflow, Endpoint, RequestFacts};
/// use agent_framework_core::types::Result;
/// use agent_framework_workflows::Workflow;
///
/// # fn build_workflow() -> Result<Workflow> { todo!() }
/// # fn example() -> Result<Endpoint> {
/// let workflow = AgUiWorkflow::per_thread(|_thread_id| build_workflow());
/// Endpoint::builder(workflow)
///     .scope(|_caller| async move { Ok(RequestFacts::scoped("tenant-1/person-7")) })
///     .build()
/// # }
/// ```
///
/// A run of the client starts the workflow with its messages. A question of the workflow ends the run with an interrupt, and the answer in
/// the next request goes to the executor that asked. A client can also go on from a checkpoint: it sends the id in `forwardedProps` as
/// `checkpointId`. Only the scope and the thread that got a question or a checkpoint can use it.
///
/// The values in `forwardedProps` go to the tools of the agents as the run value `forwarded_props`. They are of the client: do not trust
/// them. Tools of the client do not go to a workflow.
///
/// A clone is the same workflow.
#[derive(Clone)]
#[must_use]
pub struct AgUiWorkflow {
    source: Source,
    snapshots: Option<Arc<dyn SnapshotStore>>,
    checkpoints: Option<Arc<dyn CheckpointStorage>>,
    trusts_instructions: bool,
}

#[derive(Clone)]
enum Source {
    One(Arc<Served>),
    PerThread(Arc<Threads>),
}

impl fmt::Debug for AgUiWorkflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgUiWorkflow")
            .field("name", &self.name())
            .field(
                "is_per_thread",
                &matches!(self.source, Source::PerThread(_)),
            )
            .field("has_snapshots", &self.snapshots.is_some())
            .field("has_checkpoints", &self.checkpoints.is_some())
            .finish_non_exhaustive()
    }
}

impl AgUiWorkflow {
    /// One instance for all requests. It has one run at a time, and all threads share its state.
    ///
    /// A workflow with agents keeps their conversations. So it works only for the first scope that runs it. An executor of your own that
    /// keeps something of a person says it with `ExecutorBuilder::remembers_caller`. For more people use
    /// [`per_thread`](Self::per_thread).
    pub fn new(workflow: Workflow) -> Self {
        Self::of(Source::One(Arc::new(Served::new(workflow))))
    }

    /// An own instance for each thread of each scope. The function gets the id of the thread, and runs one time for each thread.
    ///
    /// It must build all new: the workflow, its agent executors and their sessions. The id comes from the client, and two people can send
    /// the same one. So do not use it alone as a key for stored data. A thread that nobody used for 7 days is forgotten, and a scope has at
    /// most 1,000 threads: the oldest one goes for a new one. All scopes together have at most 10,000, and there the scope with the most
    /// threads loses its oldest one. When all of them work at that moment, the new one gets the error `WORKFLOW_BUSY`. Use checkpoints when a question can wait longer.
    pub fn per_thread(build: impl Fn(&str) -> Result<Workflow> + Send + Sync + 'static) -> Self {
        Self::of(Source::PerThread(Arc::new(Threads::new(build))))
    }

    fn of(source: Source) -> Self {
        Self {
            source,
            snapshots: None,
            checkpoints: None,
            trusts_instructions: false,
        }
    }

    /// Keeps the conversations, so that a screen can show them again. It works only for requests with a scope.
    pub fn snapshots(mut self, store: impl SnapshotStore + 'static) -> Self {
        self.snapshots = Some(share(store, |it| it));
        self
    }

    /// Keeps the state of the workflow after each round. Without it the storage of the workflow counts, if it has one.
    pub fn checkpoints(mut self, storage: Arc<dyn CheckpointStorage>) -> Self {
        self.checkpoints = Some(storage);
        self
    }

    /// Takes messages with the role `system` or `developer` from the client. The default is no: they are left out.
    pub fn trust_client_instructions(mut self, is_on: bool) -> Self {
        self.trusts_instructions = is_on;
        self
    }

    /// Another clock for the age of a thread, for a test. Set it before the first run.
    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        if let Source::PerThread(threads) = &mut self.source
            && let Some(threads) = Arc::get_mut(threads)
        {
            threads.set_clock(clock);
        }
        self
    }

    /// Forgets the instance of a thread, in one scope or in all of them. The next request gets a new one.
    pub fn clear_thread(&self, thread_id: &str, scope: Option<&str>) {
        if let Source::PerThread(threads) = &self.source {
            threads.forget(thread_id, scope);
        }
    }

    /// Forgets the instances of all threads.
    pub fn clear_threads(&self) {
        if let Source::PerThread(threads) = &self.source {
            threads.forget_all();
        }
    }

    /// Runs the workflow for one request. Nothing starts before the first read, a dropped stream stops the run at once, and a stop
    /// token ends it in order.
    ///
    /// A failure is a `RUN_ERROR` event with a code. The log has the reason. An error of the stream says that the program is not set up
    /// well, for example a checkpoint without a storage, or that somebody stopped the run.
    pub fn run(&self, input: RunInput, context: RequestFacts) -> EventStream {
        let workflow = self.clone();
        let stop = StopToken::new();
        let outer = context.stop.clone();
        let inner = stop.clone();
        let mut events = ResponseStream::generate_with(stop, move |out| async move {
            mark_feature_used(features::AG_UI);
            run::run(workflow, input, context, out, inner).await
        });
        events.follow(&outer);
        events
    }

    fn name(&self) -> &str {
        match &self.source {
            Source::One(served) => served.workflow.name(),
            Source::PerThread(_) => "workflow",
        }
    }

    const fn is_per_thread(&self) -> bool {
        matches!(self.source, Source::PerThread(_))
    }

    /// The instance for a thread. `None`: there is no place for a new one now.
    fn served(&self, thread: &Thread) -> Result<Option<Arc<Served>>> {
        match &self.source {
            Source::One(served) => Ok(Some(Arc::clone(served))),
            Source::PerThread(threads) => threads.get(thread),
        }
    }
}

impl From<Workflow> for AgUiWorkflow {
    fn from(workflow: Workflow) -> Self {
        Self::new(workflow)
    }
}

impl EventSource for AgUiWorkflow {
    fn run(&self, input: RunInput, context: RequestFacts) -> EventStream {
        Self::run(self, input, context)
    }

    fn has_snapshots(&self) -> bool {
        self.snapshots.is_some()
    }

    fn has_checkpoints(&self) -> bool {
        true
    }

    fn check(&self) -> Result<()> {
        match &self.source {
            Source::One(served) => ownership::check(self.name(), &served.workflow),
            // Nobody knows the workflow before the first thread. Each run checks its own one.
            Source::PerThread(_) => Ok(()),
        }
    }
}
