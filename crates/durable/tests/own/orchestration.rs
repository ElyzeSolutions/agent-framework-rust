//! A turn that waits for a person, with a real agent, the worker and the scheduler in memory.

mod decisions;
mod emulator;
mod ready;
mod silent;
mod together;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{ChatResponse, Content, ErrorKind, FunctionCall, Message};
use agent_framework_core::{ChatOptions, ChatRequest, Tool};
use agent_framework_durable::backend::{OrchestrationInfo, RunPhase, RunStart};
use agent_framework_durable::durabletask::task_registry::Orchestration;
use agent_framework_durable::orchestration::{
    CANCEL, DECISION, DecidedEnd, OpenRequest, RunStatus,
};
use agent_framework_durable::{
    Backend, Decision, Decisions, DurableAgent, MemoryHub, OrchestratedAgent, RunningWorker, Tasks,
    Worker,
};
use agent_framework_testkit::{
    FakeClient, ManualClock, Reply, answer, broken_pair, in_time, results, say, tool,
};
use serde::Deserialize;
use serde_json::{Value, json};

const RUN: &str = "run-1";

/// The scheduler, the worker, and what the tool `send` did.
struct Desk {
    hub: MemoryHub,
    clock: ManualClock,
    tasks: Arc<Tasks>,
    worker: Option<RunningWorker>,
    sent: Arc<Mutex<Vec<Value>>>,
    model: FakeClient,
}

/// Asks for one approval in each round, and says then what came out.
fn model(rounds: usize) -> FakeClient {
    let rule = move |request: &ChatRequest| -> ChatResponse {
        let messages: Vec<Message> = request.messages.visible().cloned().collect();
        assert_eq!(broken_pair(&messages), None);
        let done = results(&messages);
        if done.len() < rounds {
            let to = json!({"to": format!("person {}", done.len())}).to_string();
            let id = format!("call_{}", done.len());
            answer(vec![FunctionCall::new(id, "send", to).into()])
        } else {
            let last = done.last().map_or("nothing", |(_, text)| *text);
            say(format!("done: {last}"))
        }
    };
    FakeClient::new(std::iter::repeat_n(Reply::decide(rule), 100))
}

/// The tool `send` writes down what it does.
fn send(sent: &Arc<Mutex<Vec<Value>>>) -> Tool {
    let list = Arc::clone(sent);
    tool("send", &["to"], move |arguments| {
        list.lock().unwrap().push(json!(arguments));
        "sent".to_owned()
    })
}

/// The agent with the tool `send`, which needs an approval.
fn clerk(model: &FakeClient, sent: &Arc<Mutex<Vec<Value>>>, clock: &ManualClock) -> DurableAgent {
    agent_with(model, send(sent).needs_approval(), clock)
}

fn agent_with(model: &FakeClient, tool: Tool, clock: &ManualClock) -> DurableAgent {
    let agent = ChatAgent::builder(model.clone())
        .name("clerk")
        .tools(vec![tool]);
    let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
    agent.with_clock(Arc::new(clock.clone()))
}

/// Runs the agent with decisions. The input is the text for the agent.
fn code(
    decisions: Decisions,
) -> impl Fn(&mut Orchestration<'_, '_>, Value) -> anyhow::Result<Value> {
    move |context, input| {
        let agent = OrchestratedAgent::new("clerk")?;
        let session = agent.create_session(context)?;
        let text = input.as_str().unwrap_or_default();
        let request = agent.request(context, &[Message::user(text)], ChatOptions::default())?;
        let run = agent.ask_with_decisions(context, &request, &session, decisions)?;
        let end = match run.end {
            DecidedEnd::Answered => "answered",
            DecidedEnd::Cancelled => "cancelled",
            DecidedEnd::Expired => "expired",
            other => panic!("{other:?} is new"),
        };
        Ok(json!([end, run.answer.response.text()]))
    }
}

impl Desk {
    async fn open(rounds: usize, decisions: Decisions) -> Self {
        let sent = Arc::<Mutex<Vec<Value>>>::default();
        let send = send(&sent).needs_approval();
        Self::with(model(rounds), send, sent, decisions).await
    }

    /// The model calls this tool.
    async fn with(
        model: FakeClient,
        tool: Tool,
        sent: Arc<Mutex<Vec<Value>>>,
        decisions: Decisions,
    ) -> Self {
        let clock = ManualClock::new();
        let mut tasks = Tasks::new();
        let agent = agent_with(&model, tool, &clock);
        agent.register(&mut tasks).unwrap();
        tasks
            .orchestration("send", "", [], code(decisions))
            .unwrap();
        let hub = MemoryHub::with_clock(Arc::new(clock.clone()));
        let begin = RunStart::new(RUN, "send", Some(json!("go")));
        hub.start(begin).await.unwrap();
        let mut desk = Self {
            hub,
            clock,
            tasks: Arc::new(tasks),
            worker: None,
            sent,
            model,
        };
        desk.restart();
        desk
    }

    /// The worker dies, and a new one takes its place.
    fn restart(&mut self) {
        drop(self.worker.take());
        let worker = Worker::default();
        let worker = worker.start_in_memory(&self.hub, Arc::clone(&self.tasks));
        self.worker = Some(worker.unwrap());
    }

    async fn until(
        &self,
        is_there: impl Fn(&OrchestrationInfo, &RunStatus) -> bool,
    ) -> OrchestrationInfo {
        in_time(async {
            loop {
                if let Some(state) = self.hub.run(RUN).await.unwrap()
                    && let Some(status) = &state.status
                    && is_there(&state, &RunStatus::deserialize(status).unwrap())
                {
                    return state;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
    }

    /// The open request of a round, when it is there.
    async fn request(&self, round: usize) -> OpenRequest {
        let state = self
            .until(|_, status| status.phase == "waiting" && self.round() == round)
            .await;
        let status = RunStatus::deserialize(state.status.unwrap()).unwrap();
        let [request] = status.requests.as_slice() else {
            panic!("one open request");
        };
        request.clone()
    }

    /// The number of the round. The model was asked once more.
    fn round(&self) -> usize {
        self.model.calls().saturating_sub(1)
    }

    async fn decide(&self, decision: &Decision) {
        self.raise(DECISION, json!(decision)).await;
    }

    async fn raise(&self, event: &str, content: Value) {
        self.hub.raise(RUN, event, Some(content)).await.unwrap();
    }

    async fn end(&self) -> Value {
        let state = self.until(|state, _| state.phase.is_final()).await;
        assert_eq!(state.phase, RunPhase::Completed, "{:?}", state.failure);
        state.output.unwrap()
    }

    fn sent(&self) -> Vec<Value> {
        self.sent.lock().unwrap().clone()
    }
}
