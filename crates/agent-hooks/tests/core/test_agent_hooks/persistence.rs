//! Nothing is saved before the hooks allowed it.

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::sdk::Interceptor;
use agent_framework_core::{AgentExt, Session};
use agent_framework_testkit::FakeClient;

use crate::guards::{Allow, change, deny};
use crate::runs::{Ended, hooks, play, stored};

/// One run with a session.
async fn run(
    guard: impl Interceptor + 'static,
    each_call: bool,
    is_streamed: bool,
) -> (Ended, Vec<String>) {
    let session = Session::new();
    let agent = ChatAgent::builder(FakeClient::default()).middleware(hooks(guard));
    let agent = agent.save_each_call(each_call).build().unwrap();
    let run = agent.run("hello there").session(&session);
    let end = play(run, is_streamed).await;
    (end, stored(&session, "in_memory"))
}

#[tokio::test]
async fn test_denied_output_never_becomes_durable_history() {
    for is_streamed in [false, true] {
        let (end, saved) = run(deny("output", "egress_blocked"), false, is_streamed).await;
        assert_eq!(end.reason(), "egress_blocked");
        assert_eq!(saved, [""; 0]);
    }
}

#[tokio::test]
async fn test_transformed_output_is_persisted_post_transform() {
    for is_streamed in [false, true] {
        let guard = change("output", "$target.content", "[redacted]");
        let (end, saved) = run(guard, false, is_streamed).await;
        assert_eq!(end.answer(is_streamed).text(), "[redacted]");
        assert_eq!(saved, ["hello there", "[redacted]"]);
    }
}

#[tokio::test]
async fn test_denied_response_never_persists_per_service_call() {
    for is_streamed in [false, true] {
        let guard = deny("post_model_call", "response_blocked");
        let (end, saved) = run(guard, true, is_streamed).await;
        assert_eq!(end.reason(), "response_blocked");
        assert_eq!(saved, [""; 0]);
    }
}

#[tokio::test]
async fn test_per_service_call_persistence_still_persists_on_allow() {
    let (end, saved) = run(Allow::default(), true, false).await;
    end.end.unwrap();
    assert_eq!(saved, ["hello there", "test response - hello there"]);
}
