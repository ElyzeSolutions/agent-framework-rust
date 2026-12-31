//! Compaction runs before a request, also without the tool loop.

use agent_framework_core::Compaction;
use agent_framework_core::types::{Message, Role};
use agent_framework_testkit::{FakeClient, Play};

use super::strategies::KeepLast;
use super::{compacts, direct};

fn two_messages(client: &FakeClient) -> Play {
    let messages = vec![
        Message::user("Hello"),
        Message::assistant("Previous response"),
    ];
    direct(client).messages(messages)
}

async fn sends_only_the_last_one(client: &FakeClient, play: Play, is_streamed: bool) {
    assert!(play.run(is_streamed).await.end.is_ok());
    let [request] = client.requests().try_into().unwrap();
    let roles: Vec<_> = request
        .messages
        .visible()
        .map(|message| &message.role)
        .collect();
    assert_eq!(roles, [&Role::ASSISTANT]);
}

#[tokio::test]
async fn test_base_client_applies_compaction_before_non_streaming_inner_call() {
    let client = FakeClient::default();
    let play = two_messages(&client).config(compacts(KeepLast(1)));
    sends_only_the_last_one(&client, play, false).await;
}

#[tokio::test]
async fn test_base_client_applies_compaction_before_streaming_inner_call() {
    let client = FakeClient::default();
    let play = two_messages(&client).config(compacts(KeepLast(1)));
    sends_only_the_last_one(&client, play, true).await;
}

#[tokio::test]
async fn test_base_client_per_call_compaction_override_applies_before_inner_call() {
    let client = FakeClient::default();
    let play = two_messages(&client)
        .config(compacts(KeepLast(2)))
        .request(|request| request.compaction = Compaction::new(KeepLast(1)));
    sends_only_the_last_one(&client, play, false).await;
}
