//! Middleware that has no place in an agent, because its model and its tools run in another program.

use agent_framework_agent::with_middleware;
use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{
    Agent, AgentContext, AgentExt as _, AgentInfo, AgentStream, ChatContext, Middleware,
    MiddlewareFuture, MiddlewareSet, Next, RunRequest, Session, from_fn,
};
use agent_framework_testkit::{
    Logs, check_left_out, in_time, left_out_warnings, middleware_of_all_kinds,
};

struct Remote(AgentInfo);

impl Remote {
    fn new() -> Self {
        let id = "remote-1".into();
        Self(AgentInfo {
            id,
            ..AgentInfo::default()
        })
    }
}

impl Agent for Remote {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        with_middleware(self, request, |_| {
            AgentStream::from_response(AgentResponse::new(vec![Message::assistant("done")]))
        })
    }
}

#[tokio::test]
async fn a_run_gives_one_warning() {
    check_left_out(&Remote::new(), &Session::new()).await;
}

/// The number of warnings of one run.
async fn warnings(middleware: MiddlewareSet) -> Vec<String> {
    let logs = Logs::start();
    in_time(Remote::new().run("hi").middleware(middleware))
        .await
        .unwrap();
    left_out_warnings(&logs)
}

#[tokio::test]
async fn a_middleware_that_starts_the_agent_again_gives_no_second_warning() {
    let twice = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            next.run(context).await?;
            next.run(context).await
        })
    });
    let mut set = MiddlewareSet::new().with_agent(twice);
    set.extend(middleware_of_all_kinds());
    assert_eq!(warnings(set).await.len(), 1);
}

/// An agent middleware can add others to the request.
#[tokio::test]
async fn middleware_that_comes_during_the_run_counts_too() {
    let adds = from_fn(|context: &mut AgentContext, next| {
        Box::pin(async move {
            context.request.middleware.tool = middleware_of_all_kinds().tool;
            next.run(context).await
        })
    });
    let warnings = warnings(MiddlewareSet::new().with_agent(adds)).await;
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("tool middleware"), "{warnings:?}");
    assert!(!warnings[0].contains("chat middleware"), "{warnings:?}");
}

struct Watches;

impl Middleware<ChatContext> for Watches {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move { next.run(context).await })
    }

    fn is_optional(&self) -> bool {
        true
    }
}

#[tokio::test]
async fn optional_middleware_gives_no_warning() {
    let set = MiddlewareSet::new().with_chat(Watches);
    assert_eq!(warnings(set.clone()).await, [""; 0]);
    let mut set = set;
    set.extend(middleware_of_all_kinds());
    assert_eq!(warnings(set).await.len(), 1);
}
