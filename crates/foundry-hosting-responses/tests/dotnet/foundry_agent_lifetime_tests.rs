//! `FoundryAgentLifetimeTests.cs`: an agent for one request lives as long as its answer.

use std::sync::{Arc, Mutex, Weak};

use agent_framework_core::{Agent, AgentInfo, AgentSetup, AgentStream, RunRequest};
use agent_framework_foundry_hosting::AgentSource;
use agent_framework_testkit::{Act, ActingAgent, text_updates};
use serde_json::json;
use tokio::sync::Semaphore;

use crate::support::sessions::until;
use crate::support::{Caller, Reader, agent, ask, host_of};

/// An agent that a test can miss.
struct Watched(
    ActingAgent,
    #[expect(dead_code, reason = "only its end counts")] Arc<()>,
);

impl Agent for Watched {
    fn info(&self) -> &AgentInfo {
        self.0.info()
    }

    fn setup(&self) -> Option<AgentSetup> {
        self.0.setup()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.0.respond(request)
    }
}

/// A host that makes an agent for each request. The agent says a word, waits at a gate, and says one more word.
struct Watch {
    caller: Caller,
    gate: Arc<Semaphore>,
    runs: ActingAgent,
    lives: Arc<Mutex<Vec<Weak<()>>>>,
}

impl Watch {
    fn new() -> Self {
        let gate = Arc::new(Semaphore::new(0));
        let last = Box::new(Act::Stream(text_updates("m", &["two"])));
        let runs = agent(Act::Gate(
            text_updates("m", &["one "]),
            Arc::clone(&gate),
            last,
        ));
        let lives = Arc::<Mutex<Vec<Weak<()>>>>::default();
        let (shared, made) = (runs.clone(), Arc::clone(&lives));
        let source = AgentSource::from_factory(move |_| {
            let life = Arc::new(());
            made.lock().unwrap().push(Arc::downgrade(&life));
            std::future::ready(Ok(Watched(shared.clone(), life)))
        });
        Self {
            caller: Caller::local(host_of(source)),
            gate,
            runs,
            lives,
        }
    }

    /// The only agent that the host made is still there.
    fn is_alive(&self) -> bool {
        let lives = self.lives.lock().unwrap();
        assert_eq!(lives.len(), 1);
        lives[0].strong_count() > 0
    }

    async fn is_gone(&self) {
        until(|| !self.is_alive()).await;
        assert_eq!(self.runs.open_runs(), 0);
    }
}

#[tokio::test]
async fn create_async_scoped_agent_stays_alive_until_the_event_stream_ends_async() {
    let watch = Watch::new();
    let mut reader = Reader::new(watch.caller.open(&ask("hi", true)).await);
    reader.until("response.output_text.delta").await;
    assert!(watch.is_alive());
    watch.gate.add_permits(1);
    let last = reader.until("response.completed").await;
    let text = &last["response"]["output"][0]["content"][0]["text"];
    assert_eq!(text, "one two");
    watch.is_gone().await;
}

#[tokio::test]
async fn create_async_enumeration_stopped_early_disposes_scoped_agent_async() {
    let watch = Watch::new();
    let mut reader = Reader::new(watch.caller.open(&ask("hi", true)).await);
    reader.until("response.output_text.delta").await;
    assert!(watch.is_alive());
    drop(reader);
    watch.is_gone().await;
}

#[tokio::test]
async fn background_response_scoped_agent_outlives_the_http_request_async() {
    let watch = Watch::new();
    let more = json!({"background": true});
    let reply = watch.caller.say_with("hi", false, more).await;
    let id = reply.json()["id"].as_str().unwrap().to_owned();
    watch.runs.until_open(1).await;
    assert!(watch.is_alive());
    watch.gate.add_permits(1);
    assert_eq!(watch.caller.until_done(&id).await["status"], "completed");
    watch.is_gone().await;
}
