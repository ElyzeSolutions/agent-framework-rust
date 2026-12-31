//! An agent without a model, for the tests of workflows.

use std::future::pending;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, Message, Role,
};
use agent_framework_core::{Agent, AgentInfo, AgentStream, ResponseStream, RunRequest};

/// What a [`ScriptedAgent`] does in one run.
#[derive(Debug, Clone)]
pub enum AgentReply {
    /// A whole answer. The reader of a stream gets one update for each message.
    Whole(Box<AgentResponse>),
    /// Only updates. The whole answer comes from them.
    Updates(Vec<AgentResponseUpdate>),
    /// An error.
    Broken(Error),
    /// No answer ever.
    Silent,
}

impl From<&str> for AgentReply {
    fn from(text: &str) -> Self {
        Message::assistant(text).into()
    }
}

impl From<String> for AgentReply {
    fn from(text: String) -> Self {
        Message::assistant(text).into()
    }
}

impl From<Message> for AgentReply {
    fn from(message: Message) -> Self {
        AgentResponse::from(message).into()
    }
}

impl From<Vec<Content>> for AgentReply {
    fn from(contents: Vec<Content>) -> Self {
        Message::new(Role::ASSISTANT, contents).into()
    }
}

impl From<AgentResponse> for AgentReply {
    fn from(answer: AgentResponse) -> Self {
        Self::Whole(Box::new(answer))
    }
}

impl From<Error> for AgentReply {
    fn from(error: Error) -> Self {
        Self::Broken(error)
    }
}

type Script = Box<dyn Fn(usize, &RunRequest) -> AgentReply + Send + Sync>;

/// An agent that answers what a function says, and remembers each request.
pub struct ScriptedAgent {
    info: AgentInfo,
    script: Script,
    requests: Mutex<Vec<RunRequest>>,
    open: Arc<AtomicUsize>,
}

impl ScriptedAgent {
    /// The function gets the number of the run, which begins with 1, and the request. The id of the agent is its name with `-id`.
    pub fn new<R: Into<AgentReply>>(
        name: &str,
        script: impl Fn(usize, &RunRequest) -> R + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::described(name, None, script)
    }

    /// The same with a description.
    pub fn described<R: Into<AgentReply>>(
        name: &str,
        description: Option<&str>,
        script: impl Fn(usize, &RunRequest) -> R + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            info: AgentInfo {
                id: format!("{name}-id").into(),
                name: Some(name.into()),
                description: description.map(Into::into),
            },
            script: Box::new(move |run, request| script(run, request).into()),
            requests: Mutex::default(),
            open: Arc::default(),
        })
    }

    /// An agent that always gives the same answer.
    pub fn saying(name: &str, reply: impl Into<AgentReply>) -> Arc<Self> {
        let reply = reply.into();
        Self::new(name, move |_, _| reply.clone())
    }

    /// All requests so far.
    #[must_use]
    pub fn requests(&self) -> Vec<RunRequest> {
        let requests = self.requests.lock();
        requests.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// How often it ran.
    #[must_use]
    pub fn runs(&self) -> usize {
        self.requests().len()
    }

    /// The texts of the messages of each run.
    #[must_use]
    pub fn inputs(&self) -> Vec<Vec<String>> {
        let requests = self.requests().into_iter();
        requests
            .map(|request| request.input.iter().map(Message::text).collect())
            .collect()
    }

    /// The messages of the last run. Without a run there are none.
    #[must_use]
    pub fn last_input(&self) -> Vec<Message> {
        let last = self.requests().pop();
        last.map_or_default(|request| request.input)
    }

    /// The runs that have no end yet. A dropped run has an end.
    #[must_use]
    pub fn open_runs(&self) -> usize {
        self.open.load(Ordering::SeqCst)
    }
}

/// Counts a run until its end.
struct Open(Arc<AtomicUsize>);

impl Open {
    fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(count))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Agent for ScriptedAgent {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let run = {
            let requests = self.requests.lock();
            let mut requests = requests.unwrap_or_else(PoisonError::into_inner);
            requests.push(request.clone());
            requests.len()
        };
        let reply = (self.script)(run, &request);
        let open = Open::new(&self.open);
        ResponseStream::generate(move |out| async move {
            let _open = open;
            let (updates, answer) = match reply {
                AgentReply::Whole(answer) => (answer.to_updates(), *answer),
                AgentReply::Updates(updates) => {
                    let answer = AgentResponse::from_updates(updates.iter().cloned())?;
                    (updates, answer)
                }
                AgentReply::Broken(error) => return Err(error),
                AgentReply::Silent => pending().await,
            };
            for update in updates {
                out.send(update).await;
            }
            Ok(answer)
        })
    }
}
