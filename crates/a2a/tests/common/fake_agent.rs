//! An agent without a model. It gives prepared answers and remembers the requests.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, Message, Role,
};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use futures_util::StreamExt as _;

/// What the agent does.
#[derive(Clone)]
pub enum Act {
    /// Gives this answer.
    Say(Box<AgentResponse>),
    /// Gives these updates, and then fails or not.
    Stream(Vec<AgentResponseUpdate>, Option<Error>),
    /// Works until somebody stops it.
    Wait,
    /// Panics.
    Panic,
}

/// A clone is the same agent.
#[derive(Clone)]
pub struct FakeAgent {
    info: AgentInfo,
    acts: Arc<Mutex<Vec<Act>>>,
    requests: Arc<Mutex<Vec<RunRequest>>>,
}

impl FakeAgent {
    /// An agent that does this each time.
    pub fn new(act: Act) -> Self {
        let info = AgentInfo {
            id: "agent-1".into(),
            name: Some("Test Agent".into()),
            description: Some("A test agent".into()),
        };
        let acts = Arc::new(Mutex::new(vec![act]));
        let requests = Arc::default();
        Self {
            info,
            acts,
            requests,
        }
    }

    /// An agent that says this text.
    pub fn saying(text: &str) -> Self {
        Self::answering(vec![assistant(vec![Content::text(text)])])
    }

    /// An agent that gives these messages.
    pub fn answering(messages: Vec<Message>) -> Self {
        Self::new(Act::Say(Box::new(AgentResponse::new(messages))))
    }

    /// An agent that streams these updates.
    pub fn streaming(updates: Vec<AgentResponseUpdate>) -> Self {
        Self::new(Act::Stream(updates, None))
    }

    /// An agent that fails.
    pub fn failing(error: Error) -> Self {
        Self::new(Act::Stream(Vec::new(), Some(error)))
    }

    /// All requests so far.
    pub fn requests(&self) -> Vec<RunRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Agent for FakeAgent {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        // Each run leaves something in its session.
        if let Some(session) = &request.session {
            let runs: u64 = session.get("runs").unwrap().unwrap_or_default();
            session.set("runs", runs + 1);
        }
        let stop = request.stop.clone();
        self.requests.lock().unwrap().push(request);
        let act = self.acts.lock().unwrap()[0].clone();
        let mut stream = match act {
            Act::Say(answer) => AgentStream::from_response(*answer),
            Act::Stream(updates, error) => AgentStream::generate(move |out| async move {
                for update in &updates {
                    out.send(update.clone()).await;
                }
                match error {
                    Some(error) => Err(error),
                    None => AgentResponse::from_updates(updates),
                }
            }),
            Act::Wait => AgentStream::from_future(std::future::pending()),
            Act::Panic => AgentStream::from_future(async { panic!("the test agent panics") }),
        };
        stream.follow(&stop);
        stream
    }
}

/// A message of the agent.
pub fn assistant(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

/// A text of the agent that grows.
pub fn part(id: Option<&str>, text: &str) -> AgentResponseUpdate {
    AgentResponseUpdate {
        role: Some(Role::ASSISTANT),
        message_id: id.map(str::to_owned),
        ..AgentResponseUpdate::new(vec![Content::text(text)])
    }
}

/// All items of a stream.
pub async fn all<T>(stream: futures_util::stream::BoxStream<'static, T>) -> Vec<T> {
    super::remote::in_time(stream.collect()).await
}
