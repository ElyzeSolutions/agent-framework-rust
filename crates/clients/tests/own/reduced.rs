//! Compaction for a client without an agent.

use agent_framework_clients::ChatLayers as _;
use agent_framework_compaction::SlidingWindowStrategy;
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, ChatOptions, ChatRequest, Compaction, CompactionStrategy};
use agent_framework_testkit::FakeClient;

use crate::ask;

fn long_request() -> ChatRequest {
    let messages = (0..10).map(|number| Message::user(number.to_string()));
    ChatRequest::new(messages.collect::<Vec<_>>(), ChatOptions::default())
}

fn compaction() -> Compaction {
    Compaction::new(SlidingWindowStrategy::new(2).unwrap())
}

#[tokio::test]
async fn only_the_request_gets_smaller() {
    let model = FakeClient::default();
    let client = model.clone().layers().reduced(compaction()).build();
    let request = long_request();
    ask(&client, request.clone()).await.unwrap();
    let sent = model.requests().remove(0).messages;
    let texts: Vec<_> = sent.visible().map(Message::text).collect();
    assert_eq!(texts, ["8", "9"]);
    assert_eq!(request.messages.visible().count(), 10);
}

/// Needs a history that the program keeps.
struct LocalOnly;

impl CompactionStrategy for LocalOnly {
    fn name(&self) -> &'static str {
        "local_only"
    }

    fn compact<'a>(&'a self, _: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(std::future::ready(Ok(false)))
    }

    fn requires_client_managed_history(&self) -> bool {
        true
    }
}

#[tokio::test]
async fn a_conversation_of_the_service_cannot_get_smaller_here() {
    let model = FakeClient::default();
    let compaction = Compaction::new(LocalOnly);
    let client = model.clone().layers().reduced(compaction).build();
    let mut request = long_request();
    request.options.conversation_id = Some("conversation".to_owned());
    let error = ask(&client, request).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert_eq!(model.calls(), 0);
}
