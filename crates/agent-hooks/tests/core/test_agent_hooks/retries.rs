//! A middleware inside of the hooks runs the agent two times in one run.

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{
    AgentContext, AgentExt, Halt, Middleware, MiddlewareFuture, Next, Session, from_fn,
};
use agent_framework_testkit::{FakeClient, Reply, say};

use crate::guards::{Allow, deny};
use crate::runs::{asks, history, hooks, play, stored};

/// The first call of the model fails, and the next one works.
fn flaky() -> FakeClient {
    let error = Error::new(ErrorKind::ChatClient, "attempt 1 failed");
    FakeClient::new([Reply::from(error)])
}

/// Tries again after an error.
struct RetryOnce;

impl Middleware<AgentContext> for RetryOnce {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            next.run(context).await?;
            if context.response().await.is_err() {
                context.reply = None;
                next.run(context).await?;
            }
            Ok(())
        })
    }
}

/// Reads a good answer, throws it away and tries again.
struct DrainAndRetry;

impl Middleware<AgentContext> for DrainAndRetry {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            next.run(context).await?;
            context.response().await?;
            context.reply = None;
            next.run(context).await
        })
    }
}

fn agent(client: FakeClient, set: agent_framework_core::MiddlewareSet) -> ChatAgentBuilder {
    ChatAgent::builder(client).name("retried").middleware(set)
}

async fn texts(agent: ChatAgentBuilder, is_streamed: bool) -> (Result<String>, Vec<String>) {
    let session = Session::new();
    let agent = agent.build().unwrap();
    let run = agent.run("hello there").session(&session);
    let end = play(run, is_streamed).await;
    let text = end.end.map(|answer| answer.text());
    (text, stored(&session, "in_memory"))
}

const EXCHANGE: [&str; 2] = ["hello there", "test response - hello there"];

#[tokio::test]
async fn test_retried_run_denied_output_never_becomes_durable() {
    for is_streamed in [false, true] {
        let set = hooks(deny("output", "egress_blocked")).with_agent(RetryOnce);
        let (end, saved) = texts(agent(flaky(), set), is_streamed).await;
        assert_eq!(crate::runs::reason_of(&end.unwrap_err()), "egress_blocked");
        assert_eq!(saved, [""; 0]);
    }
}

#[tokio::test]
async fn test_retried_run_allowed_output_persists_the_retry_attempt() {
    for is_streamed in [false, true] {
        let set = hooks(Allow::default()).with_agent(RetryOnce);
        let (end, saved) = texts(agent(flaky(), set), is_streamed).await;
        assert_eq!(end.unwrap(), EXCHANGE[1]);
        assert_eq!(saved, EXCHANGE);
    }
}

#[tokio::test]
async fn test_drained_and_discarded_attempt_stays_gated_on_deny() {
    for is_streamed in [false, true] {
        let set = hooks(deny("output", "egress_blocked")).with_agent(DrainAndRetry);
        let (end, saved) = texts(agent(FakeClient::default(), set), is_streamed).await;
        assert_eq!(crate::runs::reason_of(&end.unwrap_err()), "egress_blocked");
        assert_eq!(saved, [""; 0]);
    }
}

#[tokio::test]
async fn test_drained_and_discarded_attempt_flushes_on_allow() {
    for is_streamed in [false, true] {
        let set = hooks(Allow::default()).with_agent(DrainAndRetry);
        let (end, saved) = texts(agent(FakeClient::default(), set), is_streamed).await;
        assert_eq!(end.unwrap(), EXCHANGE[1]);
        assert_eq!(saved, EXCHANGE);
    }
}

#[tokio::test]
async fn test_drained_attempt_history_survives_no_result_termination() {
    for is_streamed in [false, true] {
        let ends = from_fn(|context: &mut AgentContext, next| {
            Box::pin(async move {
                next.run(context).await?;
                context.response().await?;
                context.reply = None;
                Err(Halt::Stop)
            })
        });
        let set = hooks(Allow::default()).with_agent(ends);
        let (end, saved) = texts(agent(FakeClient::default(), set), is_streamed).await;
        // Nothing goes out, but the model said it and the hooks allowed it.
        assert_eq!(end.unwrap(), "");
        assert_eq!(saved, EXCHANGE);
    }
}

#[tokio::test]
async fn test_tool_nested_run_inside_drained_attempt_persists_inline() {
    let session = Session::new();
    let sub = ChatAgent::builder(FakeClient::default()).name("sub");
    let sub = sub.provider(history("inner_history")).build().unwrap();
    let tool = sub.as_tool().shares_session().build().unwrap();
    let call = asks("c1", "sub", r#"{"task": "look this up"}"#);
    let client = FakeClient::new([call, say("attempt one answer")]);
    let set = hooks(deny("output", "egress_blocked")).with_agent(DrainAndRetry);
    let agent = agent(client, set).tools(tool);
    let agent = agent.provider(history("outer_history")).build().unwrap();
    let run = agent.run("go delegate").session(&session);
    assert_eq!(play(run, true).await.reason(), "egress_blocked");
    let expected = ["look this up", "test response - look this up"];
    assert_eq!(stored(&session, "inner_history"), expected);
    assert_eq!(stored(&session, "outer_history"), [""; 0]);
}
