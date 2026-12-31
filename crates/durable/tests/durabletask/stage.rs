//! One orchestration with one agent that a test plays itself.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Error;
use agent_framework_durable::backend::{OrchestrationInfo, RunPhase, RunStart};
use agent_framework_durable::durabletask::task_registry::Orchestration;
use agent_framework_durable::worker::{EntityCall, EntityReply, Fault};
use agent_framework_durable::{Backend, MemoryHub, Tasks, Worker};
use agent_framework_testkit::in_time;
use serde_json::Value;

/// The end of the orchestration, and what the agent got.
pub struct Played {
    pub state: OrchestrationInfo,
    pub calls: Vec<EntityCall>,
}

impl Played {
    pub fn output(&self) -> &Value {
        let failure = self.state.failure.as_ref().map(|failure| &failure.message);
        assert_eq!(self.state.phase, RunPhase::Completed, "{failure:?}");
        self.state.output.as_ref().unwrap()
    }

    /// The text of the error of the orchestration.
    pub fn failure(&self) -> &str {
        let output = &self.state.output;
        assert_eq!(self.state.phase, RunPhase::Failed, "{output:?}");
        &self.state.failure.as_ref().unwrap().message
    }
}

/// Runs the code to its end, with `answer` for the only call of the agent `test_agent`.
pub async fn play(
    answer: Result<Value, Error>,
    code: impl Fn(&mut Orchestration<'_, '_>) -> anyhow::Result<Value> + Send + Sync + 'static,
) -> Played {
    play_calls(1, answer, code).await
}

/// The same with this many calls of the agent.
pub async fn play_calls(
    count: usize,
    answer: Result<Value, Error>,
    code: impl Fn(&mut Orchestration<'_, '_>) -> anyhow::Result<Value> + Send + Sync + 'static,
) -> Played {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (seen, answer) = (Arc::clone(&calls), Arc::new(Mutex::new(answer)));
    let agent = move |call: EntityCall| -> BoxFuture<'static, Result<EntityReply, Fault>> {
        seen.lock().unwrap().push(call);
        let answer = match &*answer.lock().unwrap() {
            Ok(answer) => Ok(EntityReply {
                result: Some(answer.clone()),
                ..EntityReply::default()
            }),
            Err(error) => Err(Fault::Failed(Error::new(error.kind(), error.message()))),
        };
        Box::pin(async { answer })
    };
    let mut tasks = Tasks::new();
    tasks.entity("dafx-test_agent", agent).unwrap();
    let code = move |context: &mut Orchestration<'_, '_>, _: Value| code(context);
    tasks.orchestration("play", "", [], code).unwrap();
    let hub = MemoryHub::new();
    let worker = Worker::default()
        .start_in_memory(&hub, Arc::new(tasks))
        .unwrap();
    hub.start(RunStart::new("instance", "play", None))
        .await
        .unwrap();
    let state = in_time(async {
        loop {
            let state = hub.run("instance").await.unwrap().unwrap();
            // A signal of the orchestration can still be on its way.
            if state.phase.is_final() && calls.lock().unwrap().len() >= count {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
    .await;
    in_time(worker.stop()).await.unwrap();
    assert_eq!(calls.lock().unwrap().len(), count);
    let calls = std::mem::take(&mut *calls.lock().unwrap());
    Played { state, calls }
}
