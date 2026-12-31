//! Small parts for the tests.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::transcript::Entry;
use agent_framework_core::types::{
    AgentResponse, ChatResponse, Content, Error, ErrorKind, Message, Result, Role,
};
use agent_framework_core::{
    BoxFuture, ChatRequest, ClientInfo, ContextProvider, FinishedTurn, HistoryStore, Run, Session,
    Turn, keys,
};
use agent_framework_testkit::{FakeClient, in_time, kinds, say};
use serde_json::Value;

/// Runs whole or as a stream, and gives the answer.
pub async fn play(run: Run<'_, ChatAgent>, is_streamed: bool) -> Result<AgentResponse> {
    if is_streamed {
        in_time(run.stream().finish()).await
    } else {
        in_time(run).await
    }
}

pub fn texts<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<String> {
    messages.into_iter().map(Message::text).collect()
}

/// The last request that the model got.
pub fn last(client: &FakeClient) -> ChatRequest {
    client.requests().pop().unwrap()
}

/// The texts that the model got in its last request.
pub fn sent(client: &FakeClient) -> Vec<String> {
    texts(last(client).messages.visible())
}

pub fn entries(request: &ChatRequest) -> &[Entry] {
    request.messages.entries()
}

/// A model whose service keeps the conversations.
pub fn keeps_conversations(client: FakeClient) -> FakeClient {
    client.with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    })
}

pub fn broken() -> Error {
    Error::new(ErrorKind::ChatClient, "The service is down.")
}

/// What a provider saw, one line for each call.
#[derive(Clone, Default)]
pub struct Seen(Arc<Mutex<Vec<String>>>);

impl Seen {
    pub fn add(&self, line: String) {
        self.0.lock().unwrap().push(line);
    }

    /// Gives all lines and forgets them.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

type Change = Box<dyn Fn(&mut Turn) + Send + Sync>;

/// A provider that changes a turn, and writes down what it saw.
pub struct Probe {
    id: &'static str,
    seen: Seen,
    change: Change,
}

impl Probe {
    pub fn new(
        id: &'static str,
        seen: &Seen,
        change: impl Fn(&mut Turn) + Send + Sync + 'static,
    ) -> Self {
        Self {
            id,
            seen: seen.clone(),
            change: Box::new(change),
        }
    }

    /// A provider that adds nothing.
    pub fn quiet(id: &'static str, seen: &Seen) -> Self {
        Self::new(id, seen, |_| {})
    }
}

impl ContextProvider for Probe {
    fn id(&self) -> &str {
        self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let input = texts(&turn.input).join("|");
        self.seen.add(format!("{} before {input}", self.id));
        (self.change)(turn);
        Box::pin(std::future::ready(Ok(())))
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        let input = texts(&turn.input).join("|");
        let answer = texts(&turn.answer.messages).join("|");
        self.seen
            .add(format!("{} after {input} -> {answer}", self.id));
        Box::pin(std::future::ready(Ok(())))
    }

    fn run_failed<'a>(&'a self, turn: &'a FinishedTurn, error: &'a Error) -> BoxFuture<'a, ()> {
        let input = texts(&turn.input).join("|");
        let error = error.message();
        self.seen
            .add(format!("{} failed {input}: {error}", self.id));
        Box::pin(std::future::ready(()))
    }
}

/// A store of the program. It gives these messages, and writes down each call.
pub struct Shelf {
    pub id: &'static str,
    pub old: Vec<Message>,
    pub seen: Seen,
}

impl HistoryStore for Shelf {
    fn id(&self) -> &str {
        self.id
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.seen.add("load".to_owned());
        Box::pin(std::future::ready(Ok(self.old.clone())))
    }

    fn save<'a>(&'a self, _: &'a Session, messages: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        self.seen.add(format!("save {}", texts(messages).join("|")));
        Box::pin(std::future::ready(Ok(())))
    }
}

/// An answer of a service that keeps the conversation under this id.
pub fn in_conversation(id: &str, text: &str) -> ChatResponse {
    ChatResponse {
        conversation_id: Some(id.to_owned()),
        ..say(text)
    }
}

/// A session that continues a conversation of the service.
pub fn session_of(id: &str) -> Session {
    let session = Session::new();
    session.set_service_id(Some(id.into()));
    session
}

pub fn call(call_id: &str, name: &str) -> Content {
    Content::function_call(call_id, name, "{}")
}

/// The questions to a person in an answer.
pub fn questions(answer: &AgentResponse) -> Vec<Content> {
    answer.user_input_requests().cloned().collect()
}

/// The person says yes or no to all questions of an answer.
pub fn decide(asked: &AgentResponse, approved: bool) -> Message {
    let questions = asked.user_input_requests();
    let decisions = questions.map(|question| question.to_approval_response(approved).unwrap());
    Message::new(Role::USER, decisions.collect::<Vec<_>>())
}

/// True when a decision of a person is in these messages.
pub fn has_decision<'a>(messages: impl IntoIterator<Item = &'a Message>) -> bool {
    kinds(messages).contains(&"function_approval_response")
}

/// What the session has besides the conversation. After a complete run it is nothing.
pub fn left_in(session: &Session) -> Vec<String> {
    let state = session.state().unwrap().into_iter();
    let names = state.map(|(name, _)| name);
    names.filter(|name| name != keys::HISTORY).collect()
}

/// What the session knows about its questions, as text.
pub fn waiting(session: &Session) -> String {
    let record: Option<Value> = session.get(keys::APPROVALS).unwrap();
    record.map_or_else(String::new, |record| record.to_string())
}
