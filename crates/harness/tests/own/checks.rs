//! A check of the output around a loop.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::Result;
use agent_framework_core::{
    AgentContext, AgentExt as _, BoxFuture, ContextProvider, FinishedTurn, MiddlewareSet, Session,
    from_fn,
};
use agent_framework_harness::looping::{AgentLoop, LoopRound};
use agent_framework_testkit::{
    Decision, FakeClient, checks_output, describe, in_time, saved_history, say, tool,
};

/// Works one time for the whole loop, and remembers the answers.
#[derive(Clone, Default)]
struct AtTheEnd(Arc<Mutex<Vec<String>>>);

impl ContextProvider for AtTheEnd {
    fn id(&self) -> &'static str {
        "at-the-end"
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(turn.answer.text());
        Box::pin(std::future::ready(Ok(())))
    }

    fn once_per_turn(&self) -> bool {
        true
    }
}

/// Two rounds behind this check: what the provider and the history got.
async fn played(decision: Decision) -> (Vec<String>, Vec<String>) {
    let (provider, session) = (AtTheEnd::default(), Session::new());
    let client = FakeClient::new([say("secret 1"), say("secret 2")]);
    let twice = AgentLoop::new(|_: &LoopRound| true).max_rounds(2);
    let set = MiddlewareSet::new().with_agent(checks_output(decision));
    let agent = ChatAgent::builder(client).middleware(set.with_agent(twice));
    let agent = agent.provider(provider.clone()).build().unwrap();
    let end = in_time(agent.run("go").session(&session)).await;
    assert_eq!(end.is_err(), matches!(decision, Decision::Refuse(_)));
    let answers = provider.0.lock().unwrap().clone();
    let saved = describe(&saved_history(&session));
    let saved = saved.into_iter().filter(|one| one.starts_with("assistant"));
    (answers, saved.collect())
}

#[tokio::test]
async fn nobody_gets_a_refused_answer_of_a_loop() {
    let (answers, saved) = played(Decision::Refuse("no")).await;
    assert_eq!((answers.len(), saved.len()), (0, 0));

    let (answers, saved) = played(Decision::Allow).await;
    assert_eq!(answers.len(), 1);
    assert_eq!(
        saved,
        ["assistant:text:secret 1", "assistant:text:secret 2"]
    );

    let (answers, saved) = played(Decision::Change("clean")).await;
    assert_eq!(answers, ["clean"]);
    assert_eq!(saved, ["assistant:text:clean"]);
}

#[tokio::test]
async fn a_middleware_inside_of_a_loop_knows_the_tools() {
    let seen = Arc::<Mutex<Vec<usize>>>::default();
    let copy = Arc::clone(&seen);
    let looks = from_fn(move |context: &mut AgentContext, next| {
        copy.lock().unwrap().push(context.tools.len());
        Box::pin(async move { next.run(context).await })
    });
    let twice = AgentLoop::new(|_: &LoopRound| true).max_rounds(2);
    let set = MiddlewareSet::new().with_agent(twice).with_agent(looks);
    let agent = ChatAgent::builder(FakeClient::default()).middleware(set);
    let agent = agent.tools(tool("near", &[], |_| String::new()));
    in_time(agent.build().unwrap().run("go")).await.unwrap();
    assert_eq!(*seen.lock().unwrap(), [1, 1]);
}
