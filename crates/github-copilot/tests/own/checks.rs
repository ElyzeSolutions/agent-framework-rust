//! Middleware that checks the answer of Copilot.

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, History, MiddlewareSet, Session};
use agent_framework_testkit::{Decision, Ears, checks_output, describe, in_time, saved_history};

use crate::common::{FakeCopilot, Step, idle, message};

/// The history of a run with this decision.
async fn history(decision: Decision) -> Vec<String> {
    let fake = FakeCopilot::new([[message("secret"), idle()]]);
    let agent = fake.builder();
    let agent = agent.context_provider(History::new(SessionHistory::new()));
    let (agent, session) = (agent.build().unwrap(), Session::new());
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
    let fake = FakeCopilot::saying([Step::Raw(b"Content-Length: 1\r\n\r\n{".to_vec())]);
    let ears = Ears::default();
    let agent = fake.builder().context_provider(ears.clone());
    let error = in_time(agent.build().unwrap().run("Hi")).await.unwrap_err();
    assert_eq!(ears.lines(), [format!("Hi: {:?}", error.kind())]);
}
