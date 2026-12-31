//! Context providers around an agent that has none itself. The messages of the providers come before the ones of the caller, as in Python.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ProvidedAgent;
use agent_framework_core::types::{AgentResponseUpdate, Content, Message, Result, Role};
use agent_framework_core::{
    Agent, AgentExt as _, BoxFuture, ContextProvider, FinishedTurn, Session, Turn,
};
use agent_framework_testkit::{AgentReply, ScriptedAgent, in_time};
use futures_util::StreamExt as _;

/// What the providers of one test did, in order.
type Log = Arc<Mutex<Vec<String>>>;

/// A provider that adds one system message.
struct Adds {
    id: &'static str,
    text: &'static str,
    log: Log,
}

impl ContextProvider for Adds {
    fn id(&self) -> &str {
        self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        self.log.lock().unwrap().push(format!("{} before", self.id));
        turn.add_messages(self.id, [Message::system(self.text)]);
        Box::pin(std::future::ready(Ok(())))
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        let text = turn.answer.text();
        let input: Vec<_> = turn.input.iter().map(Message::text).collect();
        let line = format!("{} after {} -> {text}", self.id, input.join("|"));
        self.log.lock().unwrap().push(line);
        Box::pin(std::future::ready(Ok(())))
    }
}

struct Wrapped {
    inner: Arc<ScriptedAgent>,
    agent: ProvidedAgent,
    log: Log,
}

/// An agent that answers with two updates, and a provider for each of these texts.
fn wrapped(texts: &[&'static str]) -> Wrapped {
    let part = |text: &str| AgentResponseUpdate {
        role: Some(Role::ASSISTANT),
        ..AgentResponseUpdate::new(vec![Content::text(text)])
    };
    let reply = AgentReply::Updates(vec![part("Part1"), part("Part2")]);
    let inner = ScriptedAgent::saying("inner", reply);
    let log = Log::default();
    let providers = ["p1", "p2"].into_iter().zip(texts);
    let providers = providers.map(|(id, text)| {
        let log = Arc::clone(&log);
        Arc::new(Adds { id, text, log }) as Arc<dyn ContextProvider>
    });
    let next: Arc<dyn Agent> = Arc::<ScriptedAgent>::clone(&inner);
    let agent = ProvidedAgent::new(next, providers.collect()).unwrap();
    Wrapped { inner, agent, log }
}

impl Wrapped {
    /// Runs one time, and gives the texts of the updates and the texts that the inner agent got.
    async fn run(&self, is_streamed: bool) -> (Vec<String>, Vec<String>) {
        let run = self.agent.run("Hello").session(&Session::new());
        let mut updates = Vec::new();
        if is_streamed {
            let mut stream = run.stream();
            while let Some(update) = in_time(stream.next()).await {
                updates.push(update.unwrap().text());
            }
            assert_eq!(in_time(stream.finish()).await.unwrap().text(), "Part1Part2");
        } else {
            assert_eq!(in_time(run).await.unwrap().text(), "Part1Part2");
        }
        let input = self.inner.last_input();
        (updates, input.iter().map(Message::text).collect())
    }
}

#[tokio::test]
async fn run_async_single_provider_enriches_messages_and_delegates_to_inner_agent_async() {
    let wrapped = wrapped(&["Extra context"]);
    let (_, input) = wrapped.run(false).await;
    assert_eq!(input, ["Extra context", "Hello"]);
    assert_eq!(wrapped.inner.runs(), 1);
}

#[tokio::test]
async fn run_async_multiple_providers_called_in_sequence_async() {
    let wrapped = wrapped(&["From provider 1", "From provider 2"]);
    let (_, input) = wrapped.run(false).await;
    assert_eq!(input, ["From provider 1", "From provider 2", "Hello"]);
}

#[tokio::test]
async fn run_async_on_success_invoked_async_called_on_all_providers_async() {
    let wrapped = wrapped(&["one", "two"]);
    wrapped.run(false).await;
    let expected = [
        "p1 before",
        "p2 before",
        "p2 after Hello -> Part1Part2",
        "p1 after Hello -> Part1Part2",
    ];
    assert_eq!(*wrapped.log.lock().unwrap(), expected);
}

#[tokio::test]
async fn run_streaming_async_single_provider_enriches_messages_and_streams_async() {
    let (updates, input) = wrapped(&["Extra context"]).run(true).await;
    assert_eq!(updates, ["Part1", "Part2"]);
    assert_eq!(input, ["Extra context", "Hello"]);
}

#[tokio::test]
async fn run_streaming_async_multiple_providers_called_in_sequence_async() {
    let wrapped = wrapped(&["From provider 1", "From provider 2"]);
    let (_, input) = wrapped.run(true).await;
    assert_eq!(input, ["From provider 1", "From provider 2", "Hello"]);
    assert_eq!(wrapped.log.lock().unwrap().len(), 4);
}

/// .NET builds a pipeline of layers around an agent. Here each layer is an agent, so one can be around another one.
#[tokio::test]
async fn use_extension_creates_working_pipeline_async() {
    let Wrapped { inner, agent, log } = wrapped(&["Pipeline context"]);
    let outer = Adds {
        id: "outer",
        text: "Outer context",
        log,
    };
    let agent = ProvidedAgent::new(Arc::new(agent), vec![Arc::new(outer)]).unwrap();
    in_time(agent.run("Hello")).await.unwrap();
    let input = inner.last_input();
    let input: Vec<_> = input.iter().map(Message::text).collect();
    assert_eq!(input, ["Pipeline context", "Outer context", "Hello"]);
    assert_eq!(agent.provider_keys(), ["p1", "outer"]);
}

#[tokio::test]
async fn use_extension_multiple_providers_all_applied_async() {
    let wrapped = wrapped(&["P1", "P2"]);
    let (_, input) = wrapped.run(false).await;
    assert_eq!(input.len(), 3);
    assert_eq!(wrapped.agent.provider_keys(), ["p1", "p2"]);
}
