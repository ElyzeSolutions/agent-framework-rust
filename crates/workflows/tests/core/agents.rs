//! Agents for the tests of workflows.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, Message, Role};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, Delivery, ResponseStream, RunRequest, Tool,
};
use agent_framework_testkit::{FakeClient, TestAgent};

/// What an agent answers.
#[derive(Clone)]
pub enum Answer {
    /// Only updates. The whole answer comes from them.
    Updates(Vec<AgentResponseUpdate>),
    /// Updates, and an answer of its own.
    Both(Vec<AgentResponseUpdate>, AgentResponse),
    /// A whole answer. The reader of a stream gets it in one update for each message.
    Whole(AgentResponse),
}

type Script = Box<dyn Fn(usize, &RunRequest) -> Answer + Send + Sync>;

/// An agent that answers what a function says, and remembers each request.
pub struct FakeAgent {
    info: AgentInfo,
    script: Script,
    requests: Mutex<Vec<RunRequest>>,
}

/// The facts about an agent.
pub fn info(id: &str, name: &str) -> AgentInfo {
    AgentInfo {
        id: id.into(),
        name: (!name.is_empty()).then(|| name.into()),
        description: None,
    }
}

impl FakeAgent {
    /// The function gets the number of the run, which begins with 1, and the request.
    pub fn new(
        id: &str,
        name: &str,
        script: impl Fn(usize, &RunRequest) -> Answer + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            info: info(id, name),
            script: Box::new(script),
            requests: Mutex::default(),
        })
    }

    /// An agent that always says the same.
    pub fn saying(id: &str, name: &str, text: &str) -> Arc<Self> {
        let answer = AgentResponse::from(Message::assistant(text));
        Self::new(id, name, move |_, _| Answer::Whole(answer.clone()))
    }

    /// An agent that counts its runs.
    pub fn counting(id: &str, name: &str) -> Arc<Self> {
        let own = name.to_owned();
        Self::new(id, name, move |run, _| {
            let text = format!("Response #{run}: {own}");
            Answer::Whole(Message::assistant(text).into())
        })
    }

    /// All requests so far.
    pub fn requests(&self) -> Vec<RunRequest> {
        self.requests.lock().unwrap().clone()
    }

    /// How often it ran.
    pub fn runs(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    /// The messages of the last run.
    pub fn last_input(&self) -> Vec<Message> {
        self.requests().pop().unwrap().input
    }
}

impl Agent for FakeAgent {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let run = {
            let mut requests = self.requests.lock().unwrap();
            requests.push(request.clone());
            requests.len()
        };
        let (updates, answer) = match (self.script)(run, &request) {
            Answer::Updates(updates) => {
                let answer = joined(&updates);
                (updates, answer)
            }
            Answer::Both(updates, answer) => (updates, answer),
            Answer::Whole(answer) => (answer.to_updates(), answer),
        };
        ResponseStream::generate(move |out| async move {
            for update in updates {
                out.send(update).await;
            }
            Ok(answer)
        })
    }
}

/// A real tool loop as an agent, with a fake model. Its history is in the session.
pub struct LoopAgent {
    info: AgentInfo,
    agent: TestAgent,
}

impl LoopAgent {
    /// An agent with this model and these tools.
    pub fn new(name: &str, client: &FakeClient, tools: &[Tool]) -> Arc<Self> {
        Self::with(name, TestAgent::with_history(client, tools))
    }

    /// An agent with this loop.
    pub fn with(name: &str, agent: TestAgent) -> Arc<Self> {
        let info = info(&format!("{name}-id"), name);
        Arc::new(Self { info, agent })
    }
}

impl Agent for LoopAgent {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let mut agent = self.agent.clone();
        agent.options.tools.extend(request.options.tools);
        agent.values = request.values;
        ResponseStream::generate(move |out| async move {
            let session = request.session.unwrap_or_default();
            let streamed = request.delivery == Delivery::Streamed;
            let played = agent.run(&session, request.input, streamed).await;
            for update in played.updates {
                out.send(update.into()).await;
            }
            Ok(played.end?.response.into())
        })
    }
}

/// The whole answer of these updates.
pub fn joined(updates: &[AgentResponseUpdate]) -> AgentResponse {
    AgentResponse::from_updates(updates.iter().cloned()).unwrap()
}

/// One update of the assistant.
pub fn update(contents: Vec<Content>) -> AgentResponseUpdate {
    update_as(Role::ASSISTANT, contents)
}

/// One update.
pub fn update_as(role: Role, contents: Vec<Content>) -> AgentResponseUpdate {
    AgentResponseUpdate {
        role: Some(role),
        ..AgentResponseUpdate::new(contents)
    }
}

/// The answer with these contents in one message.
pub fn answer(contents: Vec<Content>) -> AgentResponse {
    Message::new(Role::ASSISTANT, contents).into()
}

/// The roles and texts of messages.
pub fn lines(messages: &[Message]) -> Vec<(String, String)> {
    let messages = messages.iter();
    messages
        .map(|message| (message.role.to_string(), message.text()))
        .collect()
}

/// The same for a comparison.
pub fn said(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    let expected = expected.iter();
    expected
        .map(|(role, text)| ((*role).to_owned(), (*text).to_owned()))
        .collect()
}
