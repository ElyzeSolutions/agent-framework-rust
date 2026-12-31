//! The history of an agent around the model calls of one run.

mod continuation;
mod local_history;
mod saved_messages;
mod service_history;

use std::sync::{Arc, Mutex, MutexGuard};

use agent_framework_core::types::{ChatResponse, Content, Message, Result};
use agent_framework_core::{
    BoxFuture, ClientInfo, ContextProvider, History, HistoryStore, Session, Tool, Turn,
};
use agent_framework_testkit::{FakeClient, Reply, TestAgent, answer, say, tool};

/// The conversation of the service in these tests.
const CONVERSATION: &str = "svc-conversation-1";

const QUESTION: &str = "What's the weather in Seattle?";
const ANSWER: &str = "It is sunny in Seattle.";

/// A history that counts how often somebody reads and writes it. All copies are the same history.
#[derive(Clone, Default)]
struct Spy(Arc<Mutex<Log>>);

#[derive(Default)]
struct Log {
    messages: Vec<Message>,
    loads: usize,
    saves: usize,
    /// How many saves there were before each request to the model.
    saves_before_call: Vec<usize>,
}

impl Spy {
    fn with(messages: impl IntoIterator<Item = Message>) -> Self {
        let spy = Self::default();
        spy.log().messages.extend(messages);
        spy
    }

    fn log(&self) -> MutexGuard<'_, Log> {
        self.0.lock().unwrap()
    }

    /// How often somebody read and wrote.
    fn counts(&self) -> (usize, usize) {
        let log = self.log();
        (log.loads, log.saves)
    }

    /// The texts of all saved messages.
    fn texts(&self) -> Vec<String> {
        let log = self.log();
        log.messages.iter().map(Message::text).collect()
    }
}

impl HistoryStore for Spy {
    fn id(&self) -> &'static str {
        "spy_history"
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        let mut log = self.log();
        log.loads += 1;
        Box::pin(std::future::ready(Ok(log.messages.clone())))
    }

    fn save<'a>(&'a self, _: &'a Session, messages: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        let mut log = self.log();
        log.saves += 1;
        log.messages.extend_from_slice(messages);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A model with these answers that notes the number of saves before each request.
fn spied(spy: &Spy, answers: impl IntoIterator<Item = ChatResponse>) -> FakeClient {
    FakeClient::new(answers.into_iter().map(|answer| {
        let spy = spy.clone();
        Reply::decide(move |_| {
            let mut log = spy.log();
            let saves = log.saves;
            log.saves_before_call.push(saves);
            answer.clone()
        })
    }))
}

/// The model asks for the weather, and then it answers.
fn weather() -> [ChatResponse; 2] {
    [answer(vec![weather_call()]), say(ANSWER)]
}

fn weather_call() -> Content {
    let arguments = r#"{"location": "Seattle"}"#;
    Content::function_call("call_1", "lookup_weather", arguments)
}

/// The same answers in the conversation of the service.
fn stored(answers: [ChatResponse; 2]) -> [ChatResponse; 2] {
    answers.map(|mut answer| {
        answer.conversation_id = Some(CONVERSATION.to_owned());
        answer
    })
}

fn lookup_weather() -> Tool {
    tool("lookup_weather", &["location"], |values| {
        format!("Weather in {}: sunny", values["location"].as_str().unwrap())
    })
}

/// The service keeps the conversation when the caller says nothing.
fn storing(client: FakeClient) -> FakeClient {
    client.with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    })
}

/// An agent that asks for the weather and saves after each model call.
fn weather_agent(client: &FakeClient, history: History) -> TestAgent {
    TestAgent::new(client, &[lookup_weather()])
        .provider(history)
        .each_call()
}

/// A context provider that only prepares the run.
struct Prepare<F>(F);

impl<F: Fn(&mut Turn) + Send + Sync> ContextProvider for Prepare<F> {
    fn id(&self) -> &'static str {
        "prepare"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        (self.0)(turn);
        Box::pin(std::future::ready(Ok(())))
    }
}
