//! An agent with prepared answers, and a hand for the tools of the background agents.
#![allow(dead_code, reason = "each test program uses a part of it")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{AgentResponse, Content, Error, ErrorKind, JsonMap, Message};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, RunRequest, Session, StopToken, ToolContext, Turn,
};
use agent_framework_harness::BackgroundAgentsProvider;
use agent_framework_harness::background::{BackgroundTaskInfo, BackgroundTaskStatus};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::support::{call, tool, turn};

/// Holds a run until somebody opens it.
#[derive(Clone, Default)]
pub struct Gate(StopToken);

impl Gate {
    pub fn open(&self) {
        self.0.stop("open");
    }

    pub async fn passed(&self) {
        self.0.stopped().await;
    }
}

#[derive(Clone)]
enum End {
    Says(&'static str),
    Fails(&'static str),
    Cancels,
}

#[derive(Clone)]
struct Step {
    gate: Option<Gate>,
    end: End,
}

/// An agent whose run number N ends as step number N says. The last step is for all later runs too.
#[derive(Clone)]
pub struct Worker {
    info: AgentInfo,
    steps: Vec<Step>,
    ignores_stop: bool,
    /// Each run has a copy as long as it lives.
    mark: Option<Arc<()>>,
    runs: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<RunRequest>>>,
}

impl Worker {
    pub fn new(name: &str) -> Self {
        Self {
            info: AgentInfo {
                id: format!("agent-{name}").into(),
                name: Some(name.into()),
                description: None,
            },
            steps: Vec::new(),
            ignores_stop: false,
            mark: None,
            runs: Arc::default(),
            requests: Arc::default(),
        }
    }

    /// An agent that never comes to its end.
    pub fn slow(name: &str) -> Self {
        Self::new(name).says("never").after(&Gate::default())
    }

    pub fn description(mut self, text: &str) -> Self {
        self.info.description = Some(text.into());
        self
    }

    fn step(mut self, end: End) -> Self {
        self.steps.push(Step { gate: None, end });
        self
    }

    pub fn says(self, text: &'static str) -> Self {
        self.step(End::Says(text))
    }

    pub fn fails(self, text: &'static str) -> Self {
        self.step(End::Fails(text))
    }

    pub fn cancels(self) -> Self {
        self.step(End::Cancels)
    }

    /// The last step waits for this gate.
    pub fn after(mut self, gate: &Gate) -> Self {
        self.steps.last_mut().unwrap().gate = Some(gate.clone());
        self
    }

    /// The agent works on when somebody stops it.
    pub fn ignores_stop(mut self) -> Self {
        self.ignores_stop = true;
        self
    }

    /// Each run holds a copy of the mark, so a test sees when a run is gone.
    pub fn with_mark(mut self, mark: &Arc<()>) -> Self {
        self.mark = Some(Arc::clone(mark));
        self
    }

    /// How many runs began.
    pub fn runs(&self) -> usize {
        self.runs.load(Ordering::SeqCst)
    }

    /// What the runs got.
    pub fn requests(&self) -> Vec<RunRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// Waits until so many runs began.
    pub async fn began(&self, runs: usize) {
        until(|| self.runs() >= runs).await;
    }
}

/// Lets other work go on until this is true.
pub async fn until(mut is_so: impl FnMut() -> bool) {
    in_time(async {
        while !is_so() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

impl Agent for Worker {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let run = self.runs.fetch_add(1, Ordering::SeqCst);
        let step = self.steps.get(run).or(self.steps.last()).cloned();
        let step = step.unwrap_or(Step {
            gate: None,
            end: End::Says("done"),
        });
        let stop = request.stop.clone();
        let ignores_stop = self.ignores_stop;
        let mark = self.mark.clone();
        self.requests.lock().unwrap().push(request);
        let canceled = || Error::new(ErrorKind::Cancelled, "The run was stopped.");
        AgentStream::from_future(async move {
            if let Some(gate) = &step.gate {
                tokio::select! {
                    () = gate.passed() => {}
                    _ = stop.stopped(), if !ignores_stop => return Err(canceled()),
                }
            }
            drop(mark);
            match step.end {
                End::Says(text) => {
                    let messages = vec![Message::assistant(text)];
                    Ok(AgentStream::from_response(AgentResponse {
                        messages,
                        ..AgentResponse::default()
                    }))
                }
                End::Fails(text) => Err(Error::new(ErrorKind::Agent, text)),
                End::Cancels => Err(canceled()),
            }
        })
    }
}

pub fn provider(workers: &[&Worker]) -> BackgroundAgentsProvider {
    let agents = workers
        .iter()
        .map(|&worker| Arc::new(worker.clone()) as Arc<dyn Agent>);
    BackgroundAgentsProvider::new(agents).unwrap()
}

/// One run of an agent that has the provider: its session and its tools.
pub struct Desk {
    pub provider: BackgroundAgentsProvider,
    pub session: Session,
    pub turn: Turn,
}

impl Desk {
    pub async fn new(workers: &[&Worker]) -> Self {
        Self::of(&provider(workers), &Session::new()).await
    }

    pub async fn of(provider: &BackgroundAgentsProvider, session: &Session) -> Self {
        Self {
            provider: provider.clone(),
            session: session.clone(),
            turn: turn(provider, session).await,
        }
    }

    /// The next run of the session.
    pub async fn next(&self) -> Self {
        Self::of(&self.provider, &self.session).await
    }

    /// The session as a store keeps it now.
    pub fn saved(&self) -> Value {
        json!(self.session)
    }

    /// A run with a session that somebody saved before.
    pub async fn restored(&self, saved: &Value) -> Self {
        let session: Session = serde_json::from_value(saved.clone()).unwrap();
        Self::of(&self.provider, &session).await
    }

    pub async fn call(&self, name: &str, arguments: Value) -> String {
        in_time(call(
            &self.turn,
            &format!("background_agents_{name}"),
            arguments,
        ))
        .await
    }

    pub async fn start(&self, agent: &str, description: &str) -> String {
        let arguments = json!({"agent_name": agent, "input": "go", "description": description});
        self.call("start_task", arguments).await
    }

    /// Waits with a context of the caller.
    pub async fn wait_with(&self, ids: &[i64], context: ToolContext) -> String {
        let name = "background_agents_wait_for_first_completion";
        let arguments: JsonMap = serde_json::from_value(json!({"task_ids": ids})).unwrap();
        let said = tool(&self.turn, name).invoke(arguments, context).await;
        let said = said.unwrap();
        said.iter().filter_map(Content::as_text).collect()
    }

    pub async fn wait(&self, ids: &[i64]) -> String {
        self.wait_with(ids, ToolContext::default()).await
    }

    pub async fn results(&self, id: i64) -> String {
        self.call("get_task_results", json!({"task_id": id})).await
    }

    pub async fn all(&self) -> String {
        self.call("get_all_tasks", json!({})).await
    }

    pub async fn go_on(&self, id: i64) -> String {
        let arguments = json!({"task_id": id, "text": "again"});
        self.call("continue_task", arguments).await
    }

    pub async fn clear(&self, id: i64) -> String {
        self.call("clear_completed_task", json!({"task_id": id}))
            .await
    }

    /// The entry in the session.
    pub fn entry(&self, id: i64) -> BackgroundTaskInfo {
        let state = self.session.get::<Value>(self.provider_id()).unwrap();
        let tasks = state.unwrap()["tasks"].take();
        let tasks: Vec<BackgroundTaskInfo> = serde_json::from_value(tasks).unwrap();
        tasks.into_iter().find(|task| task.id == id).unwrap()
    }

    fn provider_id(&self) -> &str {
        agent_framework_core::ContextProvider::id(&self.provider)
    }

    /// Waits until the run of a task ended. The session does not hear of it.
    pub async fn ended(&self, id: i64) {
        let copy: Session = serde_json::from_value(self.saved()).unwrap();
        until(|| {
            let tasks = self.provider.tasks(&copy).unwrap();
            let task = tasks.iter().find(|task| task.id == id).unwrap();
            task.status != BackgroundTaskStatus::Running
        })
        .await;
    }

    pub async fn release(&self) {
        let time = Duration::from_secs(30);
        in_time(self.provider.release_session(&self.session, time))
            .await
            .unwrap();
    }
}
