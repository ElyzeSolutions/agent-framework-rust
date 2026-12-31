//! The chain of middleware around a run of an agent.
//!
//! The last step is a stand-in for the agent. It counts its calls, so a test sees that nobody asked the model.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Error, ErrorKind, Message};
use agent_framework_core::{
    AgentContext, AgentInfo, Delivery, Endpoint, Halt, Middleware, MiddlewareFuture, Next,
    ResponseStream, RunRequest, from_fn,
};
use agent_framework_engine::run_middleware;
use agent_framework_testkit::in_time;
use futures_util::StreamExt as _;
use tokio::sync::Notify;

type Chain = Vec<Arc<dyn Middleware<AgentContext>>>;
type Log = Arc<Mutex<Vec<String>>>;

fn add(log: &Log, line: impl Into<String>) {
    log.lock().unwrap().push(line.into());
}

fn lines(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}

/// The end of the chain. It remembers the texts that reach it.
#[derive(Default)]
struct Agent {
    calls: AtomicUsize,
    input: Mutex<Vec<String>>,
}

impl Endpoint<AgentContext> for Agent {
    fn call<'a>(&'a self, context: &'a mut AgentContext) -> MiddlewareFuture<'a, AgentContext> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let messages = context.request.input.iter();
        *self.input.lock().unwrap() = messages.map(Message::text).collect();
        context.reply = Some(reply("Test response"));
        Box::pin(std::future::ready(Ok(())))
    }
}

fn reply(text: &str) -> ResponseStream<AgentResponseUpdate, AgentResponse> {
    let response = AgentResponse::new(vec![Message::assistant(text)]);
    ResponseStream::from_response(response)
}

fn context(delivery: Delivery) -> AgentContext {
    let mut request = RunRequest::new(vec![Message::user("Test message")]);
    request.delivery = delivery;
    AgentContext::new(AgentInfo::default(), request)
}

/// Logs before and after the rest of the chain, also when it fails.
fn logs(log: &Log, name: &'static str) -> Arc<dyn Middleware<AgentContext>> {
    let log = Arc::clone(log);
    Arc::new(from_fn(
        move |context: &mut AgentContext, next: Next<'_, AgentContext>| {
            let log = Arc::clone(&log);
            Box::pin(async move {
                add(&log, format!("{name}-Pre"));
                let end = next.run(context).await;
                let word = if end.is_ok() {
                    "Post"
                } else {
                    "Post-Exception"
                };
                add(&log, format!("{name}-{word}"));
                end
            })
        },
    ))
}

/// Fails before the rest of the chain.
fn fails(log: &Log) -> Arc<dyn Middleware<AgentContext>> {
    let log = Arc::clone(log);
    Arc::new(from_fn(move |_: &mut AgentContext, _| {
        add(&log, "Fails-Pre");
        let error = Error::new(ErrorKind::Middleware, "Test exception from middleware");
        Box::pin(std::future::ready(Err(Halt::Fail(error))))
    }))
}

/// The error of the whole run, wherever it comes out.
async fn error_of(chain: &Chain, agent: &Agent, delivery: Delivery) -> Error {
    match run_middleware(chain, agent, &mut context(delivery)).await {
        Err(error) => error,
        Ok(stream) => stream.unwrap().finish().await.unwrap_err(),
    }
}

#[tokio::test]
async fn ai_agent_builder_use_exception_in_middleware_chain_propagates_correctly_async() {
    let (log, agent) = (Log::default(), Agent::default());
    let chain = vec![logs(&log, "First"), fails(&log)];
    let error = error_of(&chain, &agent, Delivery::Whole).await;
    assert_eq!(error.kind(), ErrorKind::Middleware);
    assert_eq!(error.message(), "Test exception from middleware");
    let expected = ["First-Pre", "Fails-Pre", "First-Post-Exception"];
    assert_eq!(lines(&log), expected);
    assert_eq!(agent.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn multiple_middleware_exception_in_streaming_propagates_async() {
    let (log, agent) = (Log::default(), Agent::default());
    let chain = vec![logs(&log, "First"), fails(&log)];
    // There is no stream, so no reader can see an update before the error.
    let end = run_middleware(&chain, &agent, &mut context(Delivery::Streamed)).await;
    let error = end.err().unwrap();
    assert_eq!(error.message(), "Test exception from middleware");
    assert_eq!(agent.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn ai_agent_builder_use_middleware_handles_exception_recovery_works_async() {
    let (log, agent) = (Log::default(), Agent::default());
    let handles = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            let Err(Halt::Fail(_)) = next.run(context).await else {
                return Ok(());
            };
            context.reply = Some(reply("Fallback response"));
            Ok(())
        })
    });
    let chain: Chain = vec![logs(&log, "First"), Arc::new(handles), fails(&log)];
    for delivery in [Delivery::Whole, Delivery::Streamed] {
        let reply = run_middleware(&chain, &agent, &mut context(delivery)).await;
        let response = reply.unwrap().unwrap().finish().await.unwrap();
        assert_eq!(response.text(), "Fallback response");
    }
    let expected = ["First-Pre", "Fails-Pre", "First-Post"];
    assert_eq!(lines(&log), [expected, expected].concat());
}

#[tokio::test]
async fn ai_agent_builder_use_middleware_modifies_context_changes_propagate_async() {
    let changes = from_fn(|context: &mut AgentContext, next| {
        let mut messages = context.request.input.clone();
        messages.push(Message::system("Added by first middleware"));
        context.request.input = messages;
        Box::pin(async move { next.run(context).await })
    });
    let seen = Log::default();
    let log = Arc::clone(&seen);
    let looks = from_fn(move |context: &mut AgentContext, next| {
        for message in &context.request.input {
            add(&log, message.text());
        }
        Box::pin(async move { next.run(context).await })
    });
    let agent = Agent::default();
    let chain: Chain = vec![Arc::new(changes), Arc::new(looks)];
    let end = run_middleware(&chain, &agent, &mut context(Delivery::Whole)).await;
    assert!(end.unwrap().is_some());
    let expected = ["Test message", "Added by first middleware"];
    assert_eq!(lines(&seen), expected);
    assert_eq!(*agent.input.lock().unwrap(), expected);
}

#[tokio::test]
async fn ai_agent_builder_use_middleware_short_circuits_inner_agent_not_called_async() {
    let (log, agent) = (Log::default(), Agent::default());
    let answers = from_fn(|context: &mut AgentContext, _| {
        context.reply = Some(reply("Short-circuited"));
        Box::pin(std::future::ready(Ok(())))
    });
    let chain: Chain = vec![logs(&log, "First"), Arc::new(answers)];
    let reply = run_middleware(&chain, &agent, &mut context(Delivery::Whole)).await;
    let response = reply.unwrap().unwrap().finish().await.unwrap();
    assert_eq!(response.text(), "Short-circuited");
    assert_eq!(lines(&log), ["First-Pre", "First-Post"]);
    assert_eq!(agent.calls.load(Ordering::SeqCst), 0);
}

/// Rust has no token as an argument. A dropped run drops the work of all middleware, and no code after `next` runs.
#[tokio::test]
async fn ai_agent_builder_use_cancellation_token_propagation_works_correctly_async() {
    let log = Log::default();
    let started = Arc::new(Notify::new());
    let signal = Arc::clone(&started);
    let waits = from_fn(move |_: &mut AgentContext, _| {
        signal.notify_one();
        Box::pin(std::future::pending())
    });
    let chain: Chain = vec![logs(&log, "First"), logs(&log, "Second"), Arc::new(waits)];
    let task = tokio::spawn(async move {
        let mut context = context(Delivery::Whole);
        run_middleware(&chain, &Agent::default(), &mut context)
            .await
            .map(|_| ())
    });
    in_time(started.notified()).await;
    task.abort();
    assert!(in_time(task).await.unwrap_err().is_cancelled());
    assert_eq!(lines(&log), ["First-Pre", "Second-Pre"]);
    assert_eq!(Arc::strong_count(&log), 1);
}

/// In .NET the code after `next` runs at the end of the stream. Here, as in Python, it runs when the stream is open.
#[tokio::test]
async fn ai_agent_builder_use_multiple_middleware_with_separate_delegates_executes_correctly_async()
{
    for delivery in [Delivery::Whole, Delivery::Streamed] {
        let (log, agent) = (Log::default(), Agent::default());
        let chain = vec![logs(&log, "First"), logs(&log, "Second")];
        let mut context = context(delivery);
        let stream = run_middleware(&chain, &agent, &mut context).await;
        let expected = ["First-Pre", "Second-Pre", "Second-Post", "First-Post"];
        assert_eq!(lines(&log), expected);
        let mut stream = stream.unwrap().unwrap();
        while let Some(update) = stream.next().await {
            assert!(update.is_ok());
        }
        assert_eq!(stream.finish().await.unwrap().text(), "Test response");
    }
}
