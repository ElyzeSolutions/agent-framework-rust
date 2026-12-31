//! Whole workflows: the worker, the scheduler in memory and the client.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_durable::workflow::RoundEvent;
use agent_framework_durable::{
    DurableWorkflow, MemoryHub, Polling, RunningWorker, Tasks, Worker, WorkflowClient,
};
use agent_framework_testkit::in_time;
use agent_framework_workflows::{RequestInfo, Workflow};
use futures_util::TryStreamExt as _;

/// The scheduler with one worker that can stop and start again.
pub struct Shop {
    pub hub: MemoryHub,
    tasks: Arc<Tasks>,
    worker: RunningWorker,
    pub client: WorkflowClient,
}

impl Shop {
    pub fn new(name: &str, make: impl Fn() -> Workflow + Send + Sync + 'static) -> Self {
        Self::of(name, tasks_of(make))
    }

    /// A shop with these tasks. The client has the workflow with this name.
    pub fn of(name: &str, tasks: Arc<Tasks>) -> Self {
        let hub = MemoryHub::new();
        let client = WorkflowClient::new(hub.clone(), name).unwrap();
        Self {
            worker: worker(&hub, &tasks),
            client: client.with_polling(Polling::every(Duration::from_millis(5), 2000)),
            hub,
            tasks,
        }
    }

    pub async fn restart(self) -> Self {
        in_time(self.worker.stop()).await.unwrap();
        let worker = worker(&self.hub, &self.tasks);
        Self { worker, ..self }
    }

    pub async fn close(self) {
        in_time(self.worker.stop()).await.unwrap();
    }

    /// Waits for the open question of a run.
    pub async fn question(&self, run: &str) -> RequestInfo {
        question(&self.client, run).await
    }

    pub async fn texts(&self, run: &str) -> Vec<String> {
        let outputs = in_time(self.client.outputs(run)).await.unwrap();
        outputs.iter().map(|output| output.get().unwrap()).collect()
    }

    pub async fn events(&self, run: &str) -> Vec<RoundEvent> {
        let events: Result<Vec<RoundEvent>> = in_time(self.client.stream(run).try_collect()).await;
        events.unwrap()
    }
}

fn worker(hub: &MemoryHub, tasks: &Arc<Tasks>) -> RunningWorker {
    let tasks = Arc::clone(tasks);
    let worker = Worker {
        grace: Duration::from_millis(100),
        ..Worker::default()
    };
    worker.start_in_memory(hub, tasks).unwrap()
}

/// Waits for the open question of a run.
pub async fn question(client: &WorkflowClient, run: &str) -> RequestInfo {
    in_time(async {
        loop {
            if let Some(open) = client.requests(run).await.unwrap().pop() {
                return open;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
}

/// The tasks of a worker with one workflow.
pub fn tasks_of(make: impl Fn() -> Workflow + Send + Sync + 'static) -> Arc<Tasks> {
    let mut tasks = Tasks::new();
    let workflow = DurableWorkflow::new(move || Ok(make())).unwrap();
    workflow.register(&mut tasks).unwrap();
    Arc::new(tasks)
}
