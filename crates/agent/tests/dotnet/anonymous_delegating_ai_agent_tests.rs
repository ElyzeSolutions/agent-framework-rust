//! One agent middleware serves whole and streamed runs.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentContext, AgentExt as _, Delivery, MiddlewareSet, from_fn};
use agent_framework_testkit::{FakeClient, in_time, say};
use futures_util::StreamExt as _;

/// An agent with a middleware that always asks for this kind of answer, and how often the middleware ran.
fn agent(delivery: Delivery) -> (ChatAgent, Arc<AtomicUsize>) {
    let count = Arc::<AtomicUsize>::default();
    let inner = Arc::clone(&count);
    let middleware = from_fn(move |context: &mut AgentContext, next| {
        inner.fetch_add(1, Ordering::SeqCst);
        context.request.delivery = delivery;
        Box::pin(async move { next.run(context).await })
    });
    let agent = ChatAgent::builder(FakeClient::new([say("Test response")]))
        .middleware(MiddlewareSet::new().with_agent(middleware));
    (agent.build().unwrap(), count)
}

/// The middleware runs the agent whole, and a reader of the stream still gets the answer.
#[tokio::test]
async fn run_streaming_async_with_run_func_only_converts_from_run_func_async() {
    let (agent, count) = agent(Delivery::Whole);
    let mut stream = agent.run("Test message").stream();
    let answer = in_time(async {
        while let Some(update) = stream.next().await {
            update.unwrap();
        }
        stream.finish().await.unwrap()
    });
    assert_eq!(answer.await.text(), "Test response");
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

/// The middleware runs the agent as a stream, and the caller of a whole run gets one answer.
#[tokio::test]
async fn run_async_with_streaming_func_only_converts_from_streaming_func_async() {
    let (agent, count) = agent(Delivery::Streamed);
    let answer = in_time(agent.run("Test message")).await.unwrap();
    assert_eq!(answer.text(), "Test response");
    assert_eq!(count.load(Ordering::SeqCst), 1);
}
