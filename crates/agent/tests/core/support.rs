//! Small parts for the tests.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, HistoryMode, Providers, RunEnd};
use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message, Result, Role};
use agent_framework_core::{
    Agent, AgentInfo, AgentStream, BoxFuture, ContextProvider, History, HistoryStore, Run,
    RunRequest, Session, Turn,
};
use agent_framework_testkit::{contents, in_time};
use serde_json::Value;

/// A store with fixed messages. It remembers what an agent saves.
#[derive(Clone, Default)]
pub struct Recorder {
    pub id: &'static str,
    pub loads: Vec<Message>,
    pub stored: Arc<Mutex<Vec<Message>>>,
}

impl Recorder {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    pub fn texts(&self) -> Vec<String> {
        texts(&self.stored.lock().unwrap())
    }
}

impl HistoryStore for Recorder {
    fn id(&self) -> &str {
        self.id
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        Box::pin(std::future::ready(Ok(self.loads.clone())))
    }

    fn save<'a>(&'a self, _: &'a Session, messages: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        self.stored.lock().unwrap().extend_from_slice(messages);
        Box::pin(std::future::ready(Ok(())))
    }
}

pub fn assistant(text: &str) -> Message {
    Message::new(Role::ASSISTANT, vec![text.into()])
}

pub fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

pub fn one(provider: impl ContextProvider + 'static) -> Providers {
    Providers::new(vec![Arc::new(provider)]).unwrap()
}

pub fn turn(session: &Session, input: &[&str]) -> Turn {
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = input.iter().copied().map(Message::user).collect();
    turn
}

/// Ends a run with this answer.
pub async fn end(providers: &Providers, turn: Turn, answer: AgentResponse) {
    let turn = turn.finish(answer);
    let end = providers.after_run(&turn, HistoryMode::AtEnd, RunEnd::Run, &|| Ok(()));
    end.await.unwrap();
}

/// One whole run with one answer. It gives the messages that the model got before the input.
pub async fn run(
    store: impl HistoryStore + 'static,
    session: &Session,
    input: &str,
    answer: &str,
) -> Vec<Message> {
    let providers = one(History::new(store));
    let mut turn = turn(session, &[input]);
    providers
        .before_run(&mut turn, HistoryMode::AtEnd)
        .await
        .unwrap();
    let loaded = turn.context().iter().flat_map(|(_, list)| list.clone());
    let loaded = loaded.collect();
    end(
        &providers,
        turn,
        AgentResponse::new(vec![assistant(answer)]),
    )
    .await;
    loaded
}

/// One run, read as updates or as one answer.
pub async fn play<A: Agent + ?Sized>(run: Run<'_, A>, is_streamed: bool) -> Result<AgentResponse> {
    if is_streamed {
        in_time(run.stream().finish()).await
    } else {
        in_time(run).await
    }
}

/// The answers of a person to all requests for an approval.
pub fn approvals(answer: &AgentResponse, is_yes: bool) -> Vec<Content> {
    let contents = contents(&answer.messages).into_iter();
    let answers = contents.filter_map(|content| content.to_approval_response(is_yes).ok());
    let answers: Vec<_> = answers.collect();
    assert_ne!(answers.len(), 0);
    answers
}

/// An agent that shows each request to the test before the real agent gets it.
pub struct Seen<F> {
    pub agent: ChatAgent,
    pub look: F,
}

impl<F: Fn(&RunRequest) + Send + Sync> Agent for Seen<F> {
    fn info(&self) -> &AgentInfo {
        self.agent.info()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        (self.look)(&request);
        self.agent.respond(request)
    }

    fn session_keys(&self) -> Vec<String> {
        self.agent.session_keys()
    }

    fn approval_keys(&self) -> Vec<String> {
        self.agent.approval_keys()
    }
}

/// A map of JSON.
pub fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

/// The text of the only part.
pub fn only_text(contents: &[Content]) -> &str {
    assert_eq!(contents.len(), 1);
    &contents[0].as_text_content().unwrap().text
}
