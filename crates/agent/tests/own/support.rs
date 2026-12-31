//! Small parts for the tests.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{HistoryMode, Providers, RunEnd};
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{
    BoxFuture, ContextProvider, FinishedTurn, History, HistoryStore, Session, Turn,
};

/// What happened, in order.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    pub fn add(&self, line: String) {
        self.0.lock().unwrap().push(line);
    }

    /// Gives all lines and forgets them.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }

    pub fn is_empty(&self) -> bool {
        self.0.lock().unwrap().is_empty()
    }
}

/// A provider that adds one message, and logs its work. It also logs what it sees.
pub struct Noting {
    pub id: &'static str,
    pub log: Log,
    pub fails: bool,
    pub once: bool,
}

impl Noting {
    pub fn new(id: &'static str, log: &Log) -> Self {
        Self {
            id,
            log: log.clone(),
            fails: false,
            once: false,
        }
    }

    fn done(&self) -> BoxFuture<'static, Result<()>> {
        let refused = Error::new(ErrorKind::InvalidValue, "refused");
        let done = if self.fails { Err(refused) } else { Ok(()) };
        Box::pin(std::future::ready(done))
    }
}

impl ContextProvider for Noting {
    fn id(&self) -> &str {
        self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let seen: Vec<_> = turn.context().iter().map(|(id, _)| &**id).collect();
        let line = format!("{} before, sees [{}]", self.id, seen.join(" "));
        self.log.add(line);
        turn.add_messages(self.id, [Message::user(format!("from {}", self.id))]);
        self.done()
    }

    fn after_run<'a>(&'a self, _: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.log.add(format!("{} after", self.id));
        self.done()
    }

    fn once_per_turn(&self) -> bool {
        self.once
    }
}

/// A store with one old message, which logs what it saves.
#[derive(Clone)]
pub struct Store {
    pub id: &'static str,
    pub log: Log,
}

impl Store {
    pub fn new(id: &'static str, log: &Log) -> Self {
        let log = log.clone();
        Self { id, log }
    }
}

impl HistoryStore for Store {
    fn id(&self) -> &str {
        self.id
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.log.add(format!("{} loads", self.id));
        let old = vec![Message::user(format!("old of {}", self.id))];
        Box::pin(std::future::ready(Ok(old)))
    }

    fn save<'a>(&'a self, _: &'a Session, messages: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        let texts = texts(messages).join(", ");
        self.log.add(format!("{} saves {texts}", self.id));
        Box::pin(std::future::ready(Ok(())))
    }
}

pub fn history(id: &'static str, log: &Log) -> History {
    History::new(Store::new(id, log))
}

pub fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

pub fn providers(list: Vec<Arc<dyn ContextProvider>>) -> Providers {
    Providers::new(list).unwrap()
}

pub fn turn(session: &Session, input: &str) -> Turn {
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = vec![Message::user(input)];
    turn
}

/// Starts a run, and ends it with this answer.
pub async fn run(
    providers: &Providers,
    session: &Session,
    input: &str,
    mode: HistoryMode,
    end: RunEnd,
) -> Result<()> {
    let mut turn = turn(session, input);
    providers.before_run(&mut turn, mode).await?;
    let turn = turn.finish(AgentResponse::new(vec![Message::assistant("answer")]));
    providers.after_run(&turn, mode, end, &|| Ok(())).await
}
