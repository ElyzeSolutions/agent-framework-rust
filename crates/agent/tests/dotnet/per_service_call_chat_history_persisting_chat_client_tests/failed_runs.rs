//! A model call fails, and the history is saved after each call.

use agent_framework_testkit::Reply;

use super::*;
use crate::support::broken;

/// What the store and a provider saw, and how many model calls came.
async fn fail(replies: Vec<Reply>, session: &Session) -> (Vec<String>, Vec<String>) {
    let (seen, saved) = (Seen::default(), Seen::default());
    let shelf = Shelf {
        id: "shelf",
        old: Vec::new(),
        seen: saved.clone(),
    };
    let client = keeps_conversations_when(session.service_id().is_some(), replies);
    let agent = ChatAgent::builder(client)
        .save_each_call(true)
        .tools(tool("look", &[], |_| "seen".to_owned()))
        .provider(History::new(shelf))
        .provider(Probe::quiet("memory", &seen));
    let agent = agent.build().unwrap();
    let end = play(agent.run("test").session(session), false).await;
    assert_eq!(end.unwrap_err().message(), broken().message());
    (saved.take(), seen.take())
}

fn keeps_conversations_when(is_kept: bool, replies: Vec<Reply>) -> FakeClient {
    let client = FakeClient::new(replies);
    if is_kept {
        keeps_conversations(client)
    } else {
        client
    }
}

const TOLD: [&str; 2] = [
    "memory before test",
    "memory failed test: The service is down.",
];

/// The store only loads. Without a good call there is nothing to save.
#[tokio::test]
async fn run_async_notifies_provider_of_failure_when_per_service_call_persistence_active_async() {
    let (saved, seen) = fail(vec![broken().into()], &Session::new()).await;
    assert_eq!(saved, ["load"]);
    assert_eq!(seen, TOLD);
}

#[tokio::test]
async fn run_async_notifies_ai_context_providers_of_failure_by_default_async() {
    let (_, seen) = fail(vec![broken().into()], &Session::new()).await;
    assert_eq!(seen, TOLD);
}

/// The first call is saved with the question. The second one fails, and neither the question nor the failure comes two times.
#[tokio::test]
async fn run_async_deduplicates_request_messages_on_failure_during_fic_loop_async() {
    let first = Reply::from(answer(vec![call("c1", "look")]));
    let (saved, seen) = fail(vec![first, broken().into()], &Session::new()).await;
    let saves: Vec<_> = saved.iter().filter(|line| line.contains("save")).collect();
    assert_eq!(saves, ["save test|"]);
    assert_eq!(seen, TOLD);
}

#[tokio::test]
async fn run_async_notifies_providers_of_failure_when_request_has_real_conversation_id_async() {
    let session = session_of("real-conv-failure");
    let (_, seen) = fail(vec![broken().into()], &session).await;
    assert_eq!(seen, TOLD);
    assert_eq!(session.service_id(), Some("real-conv-failure".into()));
}
