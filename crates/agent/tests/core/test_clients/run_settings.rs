//! Settings of compaction for one run.

use std::sync::Arc;

use agent_framework_compaction::{
    AgentTriggeredCompactionStrategy, SlidingWindowStrategy, TokenBudgetComposedStrategy,
    TruncationStrategy,
};
use agent_framework_core::transcript::Tokenizer;
use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{ClientInfo, Compaction, CompactionStrategy as _};
use agent_framework_testkit::FakeClient;

use super::direct;
use crate::support::assistant;

/// Counts each text as this number.
struct Fixed(u64);

impl Tokenizer for Fixed {
    fn count(&self, _: &str) -> u64 {
        self.0
    }
}

#[tokio::test]
async fn test_composed_agent_triggered_compaction_rejects_service_storage() {
    let client = FakeClient::default().with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    });
    let rule = TruncationStrategy::new(2, 1).unwrap();
    let inner = AgentTriggeredCompactionStrategy::new(rule).unwrap();
    let strategy = TokenBudgetComposedStrategy::new(1, Arc::new(Fixed(1)), vec![Arc::new(inner)]);
    assert!(strategy.requires_client_managed_history());
    let play = direct(&client).request(|request| request.compaction = Compaction::new(strategy));
    let error = play.whole().await.err().unwrap();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.to_string().contains("store=False"), "{error}");
    assert_eq!(client.calls(), 0);
}

/// The strategy has no counter of its own. The one of the run counts all the same, and the request has the numbers.
#[tokio::test]
async fn test_base_client_per_call_tokenizer_override_annotates_messages() {
    let client = FakeClient::default();
    let messages = vec![Message::user("Hello"), assistant("Previous response")];
    let play = direct(&client).messages(messages).request(|request| {
        request.compaction = Compaction::new(SlidingWindowStrategy::new(2).unwrap());
        request.compaction.tokenizer = Some(Arc::new(Fixed(17)));
    });
    play.whole().await.unwrap();
    let [request] = client.requests().try_into().unwrap();
    let marks = request.messages.entries().iter().map(|entry| &entry.marks);
    let counts = marks.map(|marks| marks.group.as_ref()?.token_count);
    assert_eq!(counts.collect::<Vec<_>>(), [Some(17), Some(17)]);
}
