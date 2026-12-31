//! An agent that waits.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_testkit::agent_update;
use tokio::sync::Semaphore;

/// Its first run waits for a sign. Each run counts in the session at its end.
#[derive(Clone)]
pub(super) struct Slow {
    info: AgentInfo,
    started: Arc<AtomicUsize>,
    go: Arc<Semaphore>,
    waits_for: &'static str,
}

impl Slow {
    pub(super) fn new(waits_for: &'static str) -> Self {
        Self {
            info: AgentInfo::default(),
            started: Arc::default(),
            go: Arc::new(Semaphore::new(0)),
            waits_for,
        }
    }

    /// How many runs started.
    pub(super) fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    /// Lets one waiting run go on.
    pub(super) fn go_on(&self) {
        self.go.add_permits(1);
    }
}

impl Agent for Slow {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let this = self.clone();
        AgentStream::generate(move |out| async move {
            this.started.fetch_add(1, Ordering::SeqCst);
            let text: String = request.input.iter().map(Message::text).collect();
            if text == this.waits_for {
                this.go.acquire().await.unwrap().forget();
            }
            let session = request.session.unwrap();
            let turn = session.update("turn", |turn: &mut u64| {
                *turn += 1;
                *turn
            })?;
            let contents = vec![Content::text(turn.to_string())];
            out.send(agent_update(None, contents.clone())).await;
            let message = Message::new(Role::ASSISTANT, contents);
            Ok(AgentResponse {
                messages: vec![message],
                ..AgentResponse::default()
            })
        })
    }
}
