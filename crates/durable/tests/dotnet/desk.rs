//! An agent on a worker, and a client.

use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_durable::{
    DurableAgent, DurableClient, MemoryHub, RemoteAgent, RunningWorker, Tasks, Worker,
};
use agent_framework_testkit::{FakeClient, say};

/// The agent `writer`. It answers each turn with `done`.
pub struct Desk {
    pub client: DurableClient,
    pub model: FakeClient,
    _worker: RunningWorker,
}

impl Desk {
    pub fn new() -> Self {
        let model = FakeClient::new((0..9).map(|_| say("done")));
        let agent = ChatAgent::builder(model.clone()).name("writer");
        let mut tasks = Tasks::new();
        let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
        agent.register(&mut tasks).unwrap();
        let hub = MemoryHub::new();
        let worker = Worker::default().start_in_memory(&hub, Arc::new(tasks));
        Self {
            client: DurableClient::new(hub),
            model,
            _worker: worker.unwrap(),
        }
    }

    pub fn agent(&self) -> RemoteAgent {
        self.client.agent("writer").unwrap()
    }
}
