//! The live text of a turn, and its stop, with a real agent, the worker and the scheduler in memory.

mod attempts;
mod readers;
mod rules;
mod stops;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_core::{BoxFuture, Tool};
use agent_framework_durable::client::RunHandle;
use agent_framework_durable::journal::TurnKey;
use agent_framework_durable::live::{LiveChannel, LiveEvent, LiveKind, LivePage, MemoryLive};
use agent_framework_durable::orchestration::register_decided_runs;
use agent_framework_durable::{
    DurableAgent, DurableClient, MemoryHub, Polling, RemoteAgent, RunRequest, RunningWorker, Tasks,
    Worker,
};
use agent_framework_testkit::{FakeClient, Reply, in_time, update};
use futures_util::StreamExt;
use serde_json::json;
use tokio::sync::Notify;

/// The answer of the model in these parts.
fn parts(texts: &[&str]) -> Reply {
    let texts = texts.iter().map(|text| update(vec![Content::text(*text)]));
    Reply::Updates(texts.collect())
}

struct Room {
    hub: MemoryHub,
    _worker: RunningWorker,
    live: Arc<dyn LiveChannel>,
}

impl Room {
    fn open(live: Arc<dyn LiveChannel>, model: &FakeClient, tools: Vec<Tool>) -> Self {
        let agent = ChatAgent::builder(model.clone()).name("poet").tools(tools);
        let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
        let mut tasks = Tasks::new();
        agent
            .with_live(Arc::clone(&live))
            .register(&mut tasks)
            .unwrap();
        register_decided_runs(&mut tasks).unwrap();
        let hub = MemoryHub::new();
        let worker = Worker::default().start_in_memory(&hub, Arc::new(tasks));
        Self {
            hub,
            _worker: worker.unwrap(),
            live,
        }
    }

    fn agent(&self) -> RemoteAgent {
        let client = DurableClient::new(self.hub.clone())
            .with_live(Arc::clone(&self.live))
            .with_polling(Polling::every(Duration::from_millis(5), 1_000));
        client.agent("poet").unwrap()
    }

    async fn start(&self, id: &str) -> RunHandle {
        let request = RunRequest::new("hi", id).unwrap();
        self.agent().start(&request, None).await.unwrap()
    }
}

/// All that a reader gets, as short words.
async fn seen(handle: &RunHandle, after: Option<String>) -> Vec<String> {
    let updates = handle.updates(after).map(|one| word(&one.unwrap().kind));
    in_time(updates.collect::<Vec<_>>()).await
}

fn word(kind: &LiveKind) -> String {
    match kind {
        LiveKind::Started => "<start>".to_owned(),
        LiveKind::Update(update) => update.text(),
        LiveKind::Missing => "<missing>".to_owned(),
        LiveKind::Ended => "<end>".to_owned(),
        _ => "<new>".to_owned(),
    }
}

/// A tool that tells when it runs, and then never answers.
fn endless(started: &Arc<Notify>) -> Tool {
    let started = Arc::clone(started);
    Tool::with_schema(
        "wait",
        "",
        json!({"type": "object"}),
        move |_: JsonMap, _| {
            let started = Arc::clone(&started);
            async move {
                started.notify_one();
                std::future::pending::<String>().await
            }
        },
    )
}
