mod failed_runs;

use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentExt as _, History, Session};
use agent_framework_testkit::{FakeClient, answer, say, tool};

use crate::support::{
    Probe, Seen, Shelf, call, in_conversation, keeps_conversations, play, session_of,
};

#[tokio::test]
async fn run_async_notifies_both_providers_by_default_async() {
    for is_streamed in [false, true] {
        let (seen, saved) = (Seen::default(), Seen::default());
        let shelf = Shelf {
            id: "shelf",
            old: Vec::new(),
            seen: saved.clone(),
        };
        let agent = ChatAgent::builder(FakeClient::new([say("response")]))
            .save_each_call(true)
            .provider(History::new(shelf))
            .provider(Probe::quiet("memory", &seen));
        let agent = agent.build().unwrap();
        play(agent.run("test"), is_streamed).await.unwrap();
        assert_eq!(
            seen.take(),
            ["memory before test", "memory after test -> response"]
        );
        assert_eq!(saved.take(), ["load", "save test|response"]);
    }
}

/// Two model calls, and still one call after the run.
#[tokio::test]
async fn run_async_notifies_ai_context_providers_by_default_async() {
    let seen = Seen::default();
    let client = FakeClient::new([answer(vec![call("c1", "look")]), say("response")]);
    let agent = ChatAgent::builder(client)
        .save_each_call(true)
        .tools(tool("look", &[], |_| "seen".to_owned()))
        .provider(Probe::quiet("memory", &seen));
    let (agent, session) = (agent.build().unwrap(), Session::new());
    play(agent.run("test").session(&session), false)
        .await
        .unwrap();
    let expected = ["memory before test", "memory after test -> ||response"];
    assert_eq!(seen.take(), expected);
}

async fn run_in_conversation(is_streamed: bool) {
    let seen = Seen::default();
    let client = FakeClient::new([in_conversation("real-conv-response", "response")]);
    let agent = ChatAgent::builder(keeps_conversations(client))
        .save_each_call(true)
        .provider(Probe::quiet("memory", &seen));
    let (agent, session) = (agent.build().unwrap(), session_of("real-conv-request"));
    play(agent.run("test").session(&session), is_streamed)
        .await
        .unwrap();
    assert_eq!(
        seen.take(),
        ["memory before test", "memory after test -> response"]
    );
    assert_eq!(session.service_id(), Some("real-conv-response".into()));
}

#[tokio::test]
async fn run_async_notifies_providers_and_updates_session_when_request_has_real_conversation_id_async()
 {
    run_in_conversation(false).await;
}

#[tokio::test]
async fn run_streaming_async_notifies_providers_and_updates_session_when_request_has_real_conversation_id_async()
 {
    run_in_conversation(true).await;
}
