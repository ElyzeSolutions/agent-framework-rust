//! A memory service that writes down what it was asked.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Session, Turn};
use agent_framework_cosmos::{CosmosMemory, Memory, MemoryClient, MemorySearch, MemoryTurn};

/// What the service answers. An `Err` fails with this text.
pub struct Recorder {
    pub memories: Result<Vec<Memory>, &'static str>,
    pub procedures: Result<&'static str, &'static str>,
    pub summary: Result<Option<&'static str>, &'static str>,
    pub storage: Result<(), &'static str>,
    pub topology: Result<(), Error>,
    pub background: Duration,
    pub calls: Mutex<Vec<Call>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Search(MemorySearch),
    Procedures(String, String),
    Summary(String),
    Turn(MemoryTurn),
    Create,
    Validate,
    Prompts(PathBuf),
    Flushed,
    Close,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            memories: Ok(Vec::new()),
            procedures: Ok(""),
            summary: Ok(None),
            storage: Ok(()),
            topology: Ok(()),
            background: Duration::ZERO,
            calls: Mutex::default(),
        }
    }
}

impl Recorder {
    fn note<T>(&self, call: Call, answer: Result<T, &'static str>) -> BoxFuture<'_, Result<T>>
    where
        T: Send + 'static,
    {
        self.calls.lock().unwrap().push(call);
        let answer = answer.map_err(|text| Error::new(ErrorKind::Integration, text));
        Box::pin(async { answer })
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    pub fn searches(&self) -> Vec<MemorySearch> {
        let calls = self.calls().into_iter();
        calls
            .filter_map(|call| match call {
                Call::Search(search) => Some(search),
                _ => None,
            })
            .collect()
    }

    pub fn turns(&self) -> Vec<MemoryTurn> {
        let calls = self.calls().into_iter();
        calls
            .filter_map(|call| match call {
                Call::Turn(turn) => Some(turn),
                _ => None,
            })
            .collect()
    }
}

impl MemoryClient for Recorder {
    fn search<'a>(&'a self, search: &'a MemorySearch) -> BoxFuture<'a, Result<Vec<Memory>>> {
        self.note(Call::Search(search.clone()), self.memories.clone())
    }

    fn procedural_context<'a>(
        &'a self,
        user_id: &'a str,
        task: &'a str,
    ) -> BoxFuture<'a, Result<String>> {
        let call = Call::Procedures(user_id.into(), task.into());
        self.note(call, self.procedures.map(Into::into))
    }

    fn user_summary<'a>(&'a self, user_id: &'a str) -> BoxFuture<'a, Result<Option<String>>> {
        let answer = self.summary.map(|text| text.map(Into::into));
        self.note(Call::Summary(user_id.into()), answer)
    }

    fn add_turn<'a>(&'a self, turn: &'a MemoryTurn) -> BoxFuture<'a, Result<()>> {
        self.note(Call::Turn(turn.clone()), self.storage)
    }

    fn create_memory_store(&self) -> BoxFuture<'_, Result<()>> {
        self.note(Call::Create, Ok(()))
    }

    fn validate(&self) -> BoxFuture<'_, Result<()>> {
        self.calls.lock().unwrap().push(Call::Validate);
        Box::pin(async { self.topology.clone() })
    }

    fn use_prompts(&self, folder: &Path) {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Prompts(folder.into()));
    }

    fn flush(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            tokio::time::sleep(self.background).await;
            self.calls.lock().unwrap().push(Call::Flushed);
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        self.calls.lock().unwrap().push(Call::Close);
        Box::pin(async {})
    }
}

/// A provider with this service as a client of the program.
pub fn over(recorder: &Arc<Recorder>) -> CosmosMemory {
    let client: Arc<Recorder> = Arc::clone(recorder);
    CosmosMemory::builder()
        .memory_client(client)
        .build()
        .unwrap()
}

pub fn turn(session: &Session, input: impl IntoIterator<Item = Message>) -> Turn {
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input.extend(input);
    turn
}

/// Runs the hook before a run and returns the texts that it added.
pub async fn recall(memory: &CosmosMemory, session: &Session, text: &str) -> Vec<String> {
    let mut turn = turn(session, [Message::user(text)]);
    memory.before_run(&mut turn).await.unwrap();
    assert!(
        turn.instructions.is_empty(),
        "a memory is never an instruction"
    );
    let context = turn.context().iter();
    context
        .flat_map(|(id, messages)| {
            assert_eq!(**id, *memory.id());
            messages.iter().map(Message::text)
        })
        .collect()
}

/// Runs the hook after a run.
pub async fn remember(
    memory: &CosmosMemory,
    session: &Session,
    input: impl IntoIterator<Item = Message>,
    answer: Vec<Message>,
) {
    let turn = turn(session, input).finish(AgentResponse::new(answer));
    memory.after_run(&turn).await.unwrap();
}
