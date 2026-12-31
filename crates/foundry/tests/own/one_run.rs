//! One run at a time in a session.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{
    AgentContext, AgentExt as _, Middleware, MiddlewareFuture, MiddlewareSet, Next, Session,
};
use agent_framework_foundry::FoundryAgent;
use futures_util::StreamExt as _;
use serde_json::json;

use crate::agents::{Script, answered};

/// Counts the runs that reach it.
struct Count(Arc<AtomicUsize>);

impl Middleware<AgentContext> for Count {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { next.run(context).await })
    }
}

/// The agent, and how often its middleware ran. The inner agent takes the session only behind its middleware.
fn counted(script: &Script) -> (FoundryAgent, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let mut middleware = MiddlewareSet::default();
    middleware.agent.push(Arc::new(Count(Arc::clone(&count))));
    let agent = script
        .client()
        .as_agent(|agent| agent.middleware(middleware));
    (agent.unwrap(), count)
}

#[tokio::test]
async fn a_second_run_in_a_session_is_refused_before_anything_starts() {
    let answer = || answered("Hello", json!({}));
    let script = Script::new([answer(), answer(), answer()]);
    let (agent, count) = counted(&script);
    let session = Session::new();
    let mut first = agent.run("a").session(&session).stream();
    let work = async {
        first.next().await.unwrap().unwrap();
        let error = agent.run("b").session(&session).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(script.requests().len(), 1);
        // Another session has nothing to do with it.
        agent.run("c").session(&Session::new()).await.unwrap();
        // The answer of the first run is there, and so the session is free.
        while let Some(update) = first.next().await {
            update.unwrap();
        }
        assert!(session.begin_run().is_ok());
        first.finish().await.unwrap();
        agent.run("d").session(&session).await.unwrap();
    };
    tokio::time::timeout(Duration::from_secs(10), work)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_run_that_nobody_reads_any_more_gives_the_session_free() {
    let script = Script::new([answered("Hello", json!({}))]);
    let (agent, _) = counted(&script);
    let session = Session::new();
    // Nothing starts before the first read.
    let mut run = agent.run("a").session(&session).stream();
    assert!(session.begin_run().is_ok());
    let first = tokio::time::timeout(Duration::from_secs(10), run.next()).await;
    first.unwrap().unwrap().unwrap();
    assert!(session.begin_run().is_err());
    drop(run);
    assert!(session.begin_run().is_ok());
}
