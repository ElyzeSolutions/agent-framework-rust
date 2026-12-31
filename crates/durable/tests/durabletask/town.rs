//! A whole program: agents and orchestrations on a worker, the scheduler in memory, and a client.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use agent_framework_agent::ChatAgent;
use agent_framework_core::Tool;
use agent_framework_core::types::AgentResponse;
use agent_framework_durable::backend::{OrchestrationInfo, RunPhase, RunStart};
use agent_framework_durable::{
    Backend, DurableAgent, DurableClient, DurableRunRequest, DurableSession, MemoryHub, Polling,
    RemoteAgent, RunningWorker, SessionState, Tasks, Worker,
};
use agent_framework_testkit::{FakeClient, in_time};
use serde_json::Value;

pub struct Town {
    pub hub: MemoryHub,
    pub client: DurableClient,
    tasks: Arc<Tasks>,
    worker: Option<RunningWorker>,
}

/// An agent of the framework with this model.
pub fn agent(name: &str, model: &FakeClient, tools: Vec<Tool>) -> DurableAgent {
    let agent = ChatAgent::builder(model.clone()).name(name).tools(tools);
    DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap()
}

impl Town {
    pub fn open(fill: impl FnOnce(&mut Tasks)) -> Self {
        let mut tasks = Tasks::new();
        fill(&mut tasks);
        let hub = MemoryHub::new();
        let polling = Polling::every(Duration::from_millis(5), 2_000);
        let client = DurableClient::new(hub.clone()).with_polling(polling);
        let mut town = Self {
            hub,
            client,
            tasks: Arc::new(tasks),
            worker: None,
        };
        town.start_worker();
        town
    }

    pub fn start_worker(&mut self) {
        let worker = Worker::default().start_in_memory(&self.hub, Arc::clone(&self.tasks));
        self.worker = Some(worker.unwrap());
    }

    /// The worker dies in the middle of its work.
    pub fn kill_worker(&mut self) {
        drop(self.worker.take().unwrap());
    }

    pub fn agent(&self, name: &str) -> RemoteAgent {
        let agent = self.client.agent(name).unwrap();
        let entity = format!("dafx-{}", name.to_lowercase());
        assert!(self.tasks.names().entities.contains(&entity), "{name}");
        agent
    }

    pub async fn start(&self, name: &str, input: Value) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let start = RunStart::new(id.as_str(), name, Some(input));
        self.hub.start(start).await.unwrap();
        id
    }

    /// Waits until an orchestration is as the test wants it.
    pub async fn until(
        &self,
        id: &str,
        is_there: impl Fn(&OrchestrationInfo) -> bool,
    ) -> OrchestrationInfo {
        in_time(async {
            loop {
                let state = self.hub.run(id).await.unwrap().unwrap();
                if is_there(&state) {
                    return state;
                }
                assert!(!state.phase.is_final(), "{state:?}");
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
    }

    pub async fn end(&self, id: &str) -> OrchestrationInfo {
        self.until(id, |state| state.phase.is_final()).await
    }

    pub async fn output(&self, id: &str) -> Value {
        let state = self.end(id).await;
        assert_eq!(state.phase, RunPhase::Completed, "{:?}", state.failure);
        state.output.unwrap()
    }

    /// The JSON that the scheduler has.
    pub async fn raw(&self, session: &DurableSession) -> Value {
        let entity = session.address().unwrap().unwrap().entity().unwrap();
        let text = self.hub.entity(&entity).await.unwrap();
        text.map_or(Value::Null, |text| serde_json::from_str(&text).unwrap())
    }

    pub async fn state(&self, session: &DurableSession) -> SessionState {
        crate::state::read(&self.raw(session).await)
    }
}

/// One turn. It must succeed.
pub async fn ask(agent: &RemoteAgent, session: &DurableSession, text: &str) -> AgentResponse {
    let request = DurableRunRequest::new(text, uuid::Uuid::new_v4().to_string()).unwrap();
    let answer = in_time(agent.ask(&request, Some(session))).await;
    let answer = answer.unwrap().response;
    assert_eq!(crate::service::codes(&answer), Vec::<String>::new());
    answer
}

/// The saved answer of a turn.
pub fn answer_of(state: &SessionState, turn: &str) -> AgentResponse {
    let answer = state.response(turn, SystemTime::now().into());
    answer.unwrap().unwrap()
}
