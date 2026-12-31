//! Middleware that checks the answer of the other agent.

use agent_framework_a2a::A2AAgent;
use agent_framework_agent::SessionHistory;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, History, MiddlewareSet, Session};
use agent_framework_testkit::{Decision, Ears, checks_output, describe, in_time, saved_history};

use crate::remote::{Remote, says};

/// The history of a run with this decision.
async fn history(decision: Decision) -> Vec<String> {
    let remote = Remote::default();
    remote.add(says("m1", "secret"));
    let agent = remote.builder();
    let agent = agent.context_provider(History::new(SessionHistory::new()));
    let (agent, session) = (agent.build().await.unwrap(), Session::new());
    let set = MiddlewareSet::new().with_agent(checks_output(decision));
    let end = in_time(agent.run("Hi").session(&session).middleware(set)).await;
    if let Decision::Refuse(_) = decision {
        assert_eq!(end.unwrap_err().kind(), ErrorKind::Middleware);
    } else {
        end.unwrap();
    }
    describe(&saved_history(&session))
}

#[tokio::test]
async fn a_refused_answer_is_not_saved() {
    assert_eq!(history(Decision::Refuse("no")).await, [""; 0]);
    let changed = history(Decision::Change("clean")).await;
    assert_eq!(changed, ["user:text:Hi", "assistant:text:clean"]);
    let allowed = history(Decision::Allow).await;
    assert_eq!(allowed, ["user:text:Hi", "assistant:text:secret"]);
}

#[tokio::test]
async fn a_provider_hears_of_a_failed_run() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    // It closes each connection without an answer.
    tokio::spawn(async move { while listener.accept().await.is_ok() {} });
    let ears = Ears::default();
    let agent = A2AAgent::builder().url(&url).context_provider(ears.clone());
    let agent = agent.build().await.unwrap();
    let error = in_time(agent.run("Hi")).await.unwrap_err();
    assert_eq!(ears.lines(), [format!("Hi: {:?}", error.kind())]);
}
