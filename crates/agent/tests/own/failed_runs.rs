//! Context providers hear of a run that failed.

use std::sync::Arc;

use agent_framework_agent::{
    ChatAgent, ChatAgentBuilder, FilteredProvider, ProvidedAgent, Providers, finish_run,
};
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result};
use agent_framework_core::{
    AgentContext, AgentExt as _, BoxFuture, ContextProvider, FinishedTurn, Halt, MiddlewareSet,
    PartialRun, Session, StopToken, Turn, from_fn,
};
use agent_framework_testkit::{
    AgentReply, FakeClient, Reply, ScriptedAgent, answer, in_time, say, tool, update,
};
use futures_util::StreamExt as _;

use crate::support::{Log, Noting};

/// Logs how a run ended.
struct Ears {
    id: &'static str,
    log: Log,
}

impl Ears {
    fn new(id: &'static str, log: &Log) -> Self {
        Self {
            id,
            log: log.clone(),
        }
    }
}

impl ContextProvider for Ears {
    fn id(&self) -> &str {
        self.id
    }

    fn after_run<'a>(&'a self, _: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.log.add(format!("{} good", self.id));
        Box::pin(std::future::ready(Ok(())))
    }

    fn run_failed<'a>(&'a self, turn: &'a FinishedTurn, error: &'a Error) -> BoxFuture<'a, ()> {
        assert_eq!(turn.answer.messages, []);
        let input: Vec<_> = turn.input.iter().map(Message::text).collect();
        let made = error.detail::<PartialRun>();
        let made = made.map_or(0, |partial| partial.messages.len());
        Box::pin(async move {
            // A provider can wait here, and the caller still gets its error after it.
            tokio::task::yield_now().await;
            let input = input.join("|");
            self.log.add(format!(
                "{} {:?} {input} made {made}",
                self.id,
                error.kind()
            ));
        })
    }
}

fn broken() -> Error {
    Error::new(ErrorKind::ChatClient, "down")
}

fn agent(client: &FakeClient, log: &Log) -> ChatAgentBuilder {
    ChatAgent::builder(client.clone())
        .tools(tool("look", &[], |_| "seen".to_owned()))
        .provider(Ears::new("ears", log))
}

/// The input is still not saved, so the caller can send it again. What the run had made is in the error.
#[tokio::test]
async fn a_provider_sees_what_the_run_had_made() {
    for is_streamed in [false, true] {
        let log = Log::default();
        let call = Content::function_call("c1", "look", "{}");
        let client = FakeClient::new([
            Reply::from(answer(vec![call])),
            broken().into(),
            say("fine").into(),
        ]);
        let (agent, session) = (agent(&client, &log).build().unwrap(), Session::new());
        let run = agent.run("Hi").session(&session);
        let end = if is_streamed {
            in_time(run.stream().finish()).await
        } else {
            in_time(run).await
        };
        assert_eq!(end.unwrap_err().kind(), ErrorKind::ChatClient);
        assert_eq!(log.take(), ["ears ChatClient Hi made 2"]);
        in_time(agent.run("Hi").session(&session)).await.unwrap();
        assert_eq!(log.take(), ["ears good"]);
    }
}

/// A person stops the run. A provider hears one of both: the kept answer, or the end without one.
#[tokio::test]
async fn a_stopped_run_is_told_one_time() {
    for (keeps, expected) in [(false, "ears Cancelled Hi made 0"), (true, "ears good")] {
        let (log, stop) = (Log::default(), StopToken::new());
        let client = FakeClient::new([Reply::Silent(vec![update(vec![Content::text("Half")])])]);
        let agent = agent(&client, &log).save_stopped_runs(keeps);
        let (agent, session) = (agent.build().unwrap(), Session::new());
        let run = agent.run("Hi").session(&session).stop(&stop);
        let mut stream = run.stream();
        in_time(stream.next()).await.unwrap().unwrap();
        stop.stop("the button");
        let error = in_time(stream.finish()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Cancelled);
        assert_eq!(log.take(), [expected]);
    }
}

/// Nobody can wait for a provider when the reader is gone.
#[tokio::test]
async fn a_dropped_stream_tells_nothing() {
    let log = Log::default();
    let client = FakeClient::new([Reply::Silent(vec![update(vec![Content::text("Half")])])]);
    let (agent, session) = (agent(&client, &log).build().unwrap(), Session::new());
    let mut stream = agent.run("Hi").session(&session).stream();
    in_time(stream.next()).await.unwrap().unwrap();
    drop(stream);
    tokio::task::yield_now().await;
    assert!(log.is_empty());
    in_time(agent.run("Again").session(&session)).await.unwrap();
    assert_eq!(log.take(), ["ears good"]);
}

#[tokio::test]
async fn a_refusal_of_a_provider_is_no_failed_run() {
    let (log, other) = (Log::default(), Log::default());
    let client = FakeClient::default();
    let mut refuses = Noting::new("refuses", &other);
    refuses.fails = true;
    let agent = agent(&client, &log).provider(refuses).build().unwrap();
    assert!(in_time(agent.run("Hi")).await.is_err());
    assert!(log.is_empty());
    assert_eq!(client.calls(), 0);
}

/// A middleware tries again. The provider worked before each try, so it hears of the end of each one.
#[tokio::test]
async fn each_try_has_its_own_end() {
    let log = Log::default();
    let client = FakeClient::new([Reply::from(broken()), say("fine").into()]);
    let again = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            match next.run(context).await {
                Err(Halt::Fail(_)) => next.run(context).await,
                end => end,
            }
        })
    });
    let agent = agent(&client, &log).middleware(MiddlewareSet::new().with_agent(again));
    let agent = agent.build().unwrap();
    in_time(agent.run("Hi")).await.unwrap();
    assert_eq!(log.take(), ["ears ChatClient Hi made 0", "ears good"]);
}

#[tokio::test]
async fn a_filter_counts_for_a_failed_run_too() {
    let log = Log::default();
    let client = FakeClient::new([Reply::from(broken())]);
    let filtered = FilteredProvider::new(Ears::new("ears", &log)).unwrap();
    let filtered = filtered.saved_input(|_| vec![Message::user("hidden")]);
    let agent = ChatAgent::builder(client).provider(filtered);
    let agent = agent.build().unwrap();
    assert!(in_time(agent.run("Hi")).await.is_err());
    assert_eq!(log.take(), ["ears ChatClient hidden made 0"]);
}

/// The other two ways to run providers: around any agent, and in an agent of the program.
#[tokio::test]
async fn providers_outside_of_a_chat_agent_hear_it_too() {
    let log = Log::default();
    let two: Vec<Arc<dyn ContextProvider>> = vec![
        Arc::new(Ears::new("one", &log)),
        Arc::new(Ears::new("two", &log)),
    ];
    let expected = ["two ChatClient Hi made 0", "one ChatClient Hi made 0"];
    let inner = ScriptedAgent::saying("inner", AgentReply::Broken(broken()));
    let agent = ProvidedAgent::new(inner, two.clone()).unwrap();
    let error = in_time(agent.run("Hi")).await.unwrap_err();
    assert_eq!(error.message(), "down");
    assert_eq!(log.take(), expected);

    let mut turn = Turn::default();
    turn.input = vec![Message::user("Hi")];
    let providers = Providers::new(two).unwrap();
    let end = finish_run(&providers, turn, Err(broken())).await;
    assert_eq!(end.unwrap_err().message(), "down");
    assert_eq!(log.take(), expected);
}
