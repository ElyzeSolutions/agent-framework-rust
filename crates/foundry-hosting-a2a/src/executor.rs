//! Starts the work of a task.

use std::sync::Arc;

use agent_framework_a2a::TaskPlace;
use agent_framework_a2a::protocol::{A2AError, StreamResponse, TaskState};
use agent_framework_a2a::server::{AgentExecutor, ExecutorContext};
use agent_framework_hosting::Work;
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};

use crate::caller::Caller;
use crate::emit::{Events, events};
use crate::request::HostedA2ARequest;
use crate::runs::{Known, Run};
use crate::shared::{Job, Shared};
use crate::turn::Turn;
use crate::workflow;

pub(crate) struct Executor(pub(crate) Arc<Shared>);

pub(crate) fn is_waiting(state: &TaskState) -> bool {
    matches!(state, TaskState::InputRequired | TaskState::AuthRequired)
}

impl AgentExecutor for Executor {
    /// The work has a task of its own. It also goes on when the caller leaves: the task belongs to the caller, and it can come back.
    fn execute(
        &self,
        context: ExecutorContext,
    ) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        let caller = Caller::read(&context.service_params);
        let (Some(caller), Some(message)) = (caller, context.message) else {
            let error = A2AError::invalid_params("An A2A message is required.");
            return stream::iter([Err(error)]).boxed();
        };
        let shared = &self.0;
        let waiting = context
            .stored_task
            .filter(|task| is_waiting(&task.status.state));
        let known = match (&caller.mark, &waiting) {
            (Some(mark), Some(task)) => Known::At(mark.clone(), task.status.state.clone()),
            _ => Known::Nothing,
        };
        let run = Arc::new(Run::new(caller.context.call_id.clone(), known));
        // From here on a request that cancels the task finds the run.
        let guard = shared.runs.enter(&caller.owner, &context.task_id, &run);
        let open = shared.open.start();
        let place = TaskPlace {
            task_id: context.task_id.clone(),
            context_id: context.context_id.clone(),
        };
        let request = HostedA2ARequest {
            context: caller.context.clone(),
            message,
            task_id: context.task_id,
            context_id: context.context_id,
            task: waiting,
            metadata: context.metadata,
        };
        let shared = Arc::clone(shared);
        let work = Work::start(run.stop.clone(), move |out| async move {
            let events = Events::new(place, run, out);
            match &shared.job {
                Job::Agent(job) => {
                    let turn = Turn::new(&shared, job, caller, request, &events);
                    turn.work().await;
                }
                Job::Workflow(source) => workflow::work(&shared, source, request, &events).await,
            }
        });
        events(work, guard, open)
    }

    /// The run writes its own end, and a task that waits has no run.
    fn cancel(&self, _: ExecutorContext) -> BoxStream<'static, Result<StreamResponse, A2AError>> {
        stream::empty().boxed()
    }
}
