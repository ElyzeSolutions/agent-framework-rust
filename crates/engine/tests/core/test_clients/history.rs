//! A strategy that changes the history makes sense only when the program keeps the history.

use std::sync::Arc;

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{BoxFuture, ChatOptions, ClientInfo, CompactionStrategy};
use agent_framework_engine::LOCAL_HISTORY_CONVERSATION;
use agent_framework_testkit::FakeClient;

use super::strategies::ForLocalHistory;
use super::{compacts, direct};

/// A strategy around another one.
struct Around(Arc<dyn CompactionStrategy>);

impl CompactionStrategy for Around {
    fn name(&self) -> &'static str {
        "around"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        self.0.compact(messages)
    }

    fn requires_client_managed_history(&self) -> bool {
        self.0.requires_client_managed_history()
    }
}

/// The service of this client keeps the conversation when nobody says something else.
fn stores() -> FakeClient {
    FakeClient::default().with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    })
}

async fn is_refused(
    client: FakeClient,
    strategy: impl CompactionStrategy + 'static,
    given: ChatOptions,
    is_streamed: bool,
) {
    let play = direct(&client)
        .config(compacts(strategy))
        .request(|request| request.options = given);
    let error = play.run(is_streamed).await.end.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    let text = error.to_string();
    assert!(text.contains("store=False"), "{text}");
    assert!(text.contains("service-managed continuation"), "{text}");
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_agent_triggered_compaction_rejects_default_service_storage() {
    for is_streamed in [false, true] {
        is_refused(
            stores(),
            ForLocalHistory,
            ChatOptions::default(),
            is_streamed,
        )
        .await;
    }
}

#[tokio::test]
async fn test_agent_triggered_compaction_rejects_explicit_store_true() {
    let given = ChatOptions {
        store: Some(true),
        ..ChatOptions::default()
    };
    is_refused(FakeClient::default(), ForLocalHistory, given, false).await;
}

#[tokio::test]
async fn test_nested_agent_triggered_compaction_rejects_service_storage() {
    let strategy = Around(Arc::new(ForLocalHistory));
    is_refused(stores(), strategy, ChatOptions::default(), false).await;
}

#[tokio::test]
async fn test_agent_triggered_compaction_rejects_service_conversation_id() {
    let given = ChatOptions {
        store: Some(false),
        conversation_id: Some("service-conversation".to_owned()),
        ..ChatOptions::default()
    };
    is_refused(FakeClient::default(), ForLocalHistory, given, false).await;
}

#[tokio::test]
async fn test_agent_triggered_compaction_allows_client_managed_history() {
    for conversation_id in [None, Some(LOCAL_HISTORY_CONVERSATION.to_owned())] {
        let play = direct(&stores())
            .config(compacts(ForLocalHistory))
            .request(|request| {
                request.options.store = Some(false);
                request.options.conversation_id = conversation_id;
            });
        let answer = play.whole().await.unwrap();
        assert_eq!(answer.response.text(), "test response - hello");
    }
}
