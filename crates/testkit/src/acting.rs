//! An agent without a model.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, Message, Role,
};
use agent_framework_core::{
    Agent, AgentInfo, AgentSetup, AgentStream, Emitter, RunRequest, StateId,
};
use tokio::sync::Semaphore;

use crate::in_time;

/// What a [`ActingAgent`] does in one run.
#[derive(Clone)]
pub enum Act {
    /// Gives this answer without updates.
    Say(Box<AgentResponse>),
    /// Gives these updates, and an answer that is made of them.
    Stream(Vec<AgentResponseUpdate>),
    /// Gives these updates, and then this answer.
    Both(Vec<AgentResponseUpdate>, Box<AgentResponse>),
    /// Gives these updates and fails then.
    Break(Vec<AgentResponseUpdate>, Error),
    /// Gives these updates and works then until somebody stops it.
    Wait(Vec<AgentResponseUpdate>),
    /// Gives these updates, waits until the test adds a permit, and does this act then.
    Gate(Vec<AgentResponseUpdate>, Arc<Semaphore>, Box<Act>),
    /// Gives this update again and again.
    Endless(Box<AgentResponseUpdate>),
    /// Panics.
    Panic,
    /// Looks at the request first.
    Decide(Arc<dyn Fn(&RunRequest) -> Act + Send + Sync>),
}

impl Act {
    /// Looks at the request first.
    pub fn decide(rule: impl Fn(&RunRequest) -> Self + Send + Sync + 'static) -> Self {
        Self::Decide(Arc::new(rule))
    }

    /// Says this text without updates.
    pub fn say(text: impl Into<String>) -> Self {
        Self::Say(Box::new(AgentResponse::new(vec![Message::assistant(text)])))
    }
}

#[derive(Default)]
struct State {
    acts: Mutex<VecDeque<Act>>,
    requests: Mutex<Vec<RunRequest>>,
    open: AtomicUsize,
    sent: AtomicUsize,
}

/// An agent that does what the test says and remembers its requests. The last act stays for all later runs. Each run counts itself in
/// its session, under `runs`. A clone is the same agent.
#[derive(Clone)]
pub struct ActingAgent {
    info: AgentInfo,
    setup: Option<AgentSetup>,
    state_ids: Vec<StateId>,
    state: Arc<State>,
}

impl ActingAgent {
    /// An agent that does this in each run.
    #[must_use]
    pub fn new(act: Act) -> Self {
        crate::logs::listen();
        let info = AgentInfo {
            id: "agent-1".into(),
            name: Some("Test Agent".into()),
            description: Some("A test agent".into()),
        };
        let agent = Self {
            info,
            setup: None,
            state_ids: Vec::new(),
            state: Arc::default(),
        };
        agent.then(act)
    }

    /// An agent that says this text without updates.
    pub fn saying(text: impl Into<String>) -> Self {
        Self::new(Act::say(text))
    }

    /// An agent that streams these texts in one message.
    #[must_use]
    pub fn streaming(texts: &[&str]) -> Self {
        Self::new(Act::Stream(text_updates("msg-1", texts)))
    }

    /// The next run does this.
    #[must_use]
    pub fn then(self, act: Act) -> Self {
        lock(&self.state.acts).push_back(act);
        self
    }

    /// Changes who the agent is.
    #[must_use]
    pub fn with_info(mut self, change: impl FnOnce(&mut AgentInfo)) -> Self {
        change(&mut self.info);
        self
    }

    /// The agent says how it is set up. Without this, it is an agent of somebody else.
    #[must_use]
    pub fn with_setup(mut self, setup: AgentSetup) -> Self {
        self.setup = Some(setup);
        self
    }

    /// The agent remembers something itself, as a workflow does. A clone has the same memory.
    #[must_use]
    pub fn remembering(mut self) -> Self {
        self.state_ids.push(StateId::new());
        self
    }

    /// All requests so far.
    #[must_use]
    pub fn requests(&self) -> Vec<RunRequest> {
        lock(&self.state.requests).clone()
    }

    /// The texts of the input of each request so far.
    #[must_use]
    pub fn inputs(&self) -> Vec<Vec<String>> {
        let requests = self.requests();
        let texts = |request: &RunRequest| request.input.iter().map(Message::text).collect();
        requests.iter().map(texts).collect()
    }

    /// How many runs work now.
    #[must_use]
    pub fn open_runs(&self) -> usize {
        self.state.open.load(Ordering::SeqCst)
    }

    /// How many updates the reader of a run took.
    #[must_use]
    pub fn sent(&self) -> usize {
        self.state.sent.load(Ordering::SeqCst)
    }

    /// Waits until this number of runs works.
    pub async fn until_open(&self, count: usize) {
        in_time(async {
            while self.open_runs() != count {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await;
    }

    fn next_act(&self, request: &RunRequest) -> Act {
        let mut acts = lock(&self.state.acts);
        let act = if acts.len() > 1 {
            acts.pop_front()
        } else {
            acts.front().cloned()
        };
        drop(acts);
        let mut act = act.unwrap_or_else(|| Act::say("ok"));
        while let Act::Decide(rule) = act {
            act = rule(request);
        }
        act
    }
}

impl Agent for ActingAgent {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn setup(&self) -> Option<AgentSetup> {
        self.setup.clone()
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.state_ids.clone()
    }

    #[expect(clippy::panic, reason = "a test wants it")]
    fn respond(&self, request: RunRequest) -> AgentStream {
        if let Some(session) = &request.session {
            // A damaged counter shows itself in the test.
            let _ = session.update("runs", |runs: &mut u64| *runs += 1);
        }
        let act = self.next_act(&request);
        let stop = request.stop.clone();
        lock(&self.state.requests).push(request);
        let state = Arc::clone(&self.state);
        let mut stream = AgentStream::generate(|out| async move {
            state.open.fetch_add(1, Ordering::SeqCst);
            let _open = Open(Arc::clone(&state));
            let mut act = act;
            while let Act::Gate(updates, gate, next) = act {
                send(&state, &out, &updates).await;
                if let Ok(permit) = gate.acquire().await {
                    permit.forget();
                }
                act = *next;
            }
            match act {
                Act::Say(answer) => Ok(*answer),
                Act::Stream(updates) => {
                    send(&state, &out, &updates).await;
                    AgentResponse::from_updates(updates)
                }
                Act::Both(updates, answer) => {
                    send(&state, &out, &updates).await;
                    Ok(*answer)
                }
                Act::Break(updates, error) => {
                    send(&state, &out, &updates).await;
                    Err(error)
                }
                Act::Wait(updates) => {
                    send(&state, &out, &updates).await;
                    std::future::pending().await
                }
                Act::Endless(update) => loop {
                    send(&state, &out, std::slice::from_ref(&*update)).await;
                    // Else a test with one thread could never stop it.
                    tokio::task::yield_now().await;
                },
                Act::Panic => panic!("the test agent panics"),
                Act::Decide(_) | Act::Gate(..) => Ok(AgentResponse::default()),
            }
        });
        stream.follow(&stop);
        stream
    }
}

/// The updates of one message that grows.
#[must_use]
pub fn text_updates(message_id: &str, texts: &[&str]) -> Vec<AgentResponseUpdate> {
    let update = |text: &&str| agent_update(Some(message_id), vec![Content::text(*text)]);
    texts.iter().map(update).collect()
}

/// An update of the assistant.
#[must_use]
pub fn agent_update(message_id: Option<&str>, contents: Vec<Content>) -> AgentResponseUpdate {
    let mut update = AgentResponseUpdate::new(contents);
    update.role = Some(Role::ASSISTANT);
    update.message_id = message_id.map(str::to_owned);
    update
}

async fn send(state: &State, out: &Emitter<AgentResponseUpdate>, updates: &[AgentResponseUpdate]) {
    for update in updates {
        out.send(update.clone()).await;
        state.sent.fetch_add(1, Ordering::SeqCst);
    }
}

struct Open(Arc<State>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
