//! A client without an agent that counts tokens. In Python each client has a counter of its own; here a layer has it.

use std::sync::Arc;

use agent_framework_clients::ChatLayers as _;
use agent_framework_core::transcript::Tokenizer;
use agent_framework_core::types::Message;
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Compaction};
use agent_framework_testkit::{FakeClient, in_time};

/// Counts each text as this number.
struct Fixed(u64);

impl Tokenizer for Fixed {
    fn count(&self, _: &str) -> u64 {
        self.0
    }
}

/// The client counts with this number, and has no strategy.
fn counting(client: &FakeClient, tokens: u64) -> Arc<dyn ChatClient> {
    let compaction = Compaction {
        strategy: None,
        tokenizer: Some(Arc::new(Fixed(tokens))),
    };
    client.clone().layers().reduced(compaction).build()
}

/// The counts on the messages of the only request.
async fn counts(client: &FakeClient, asked: &dyn ChatClient) -> Vec<Option<u64>> {
    let messages = vec![
        Message::user("Hello"),
        Message::assistant("Previous response"),
    ];
    let request = ChatRequest::new(messages, ChatOptions::default());
    in_time(asked.respond(request).finish()).await.unwrap();
    let [request] = client.requests().try_into().unwrap();
    let marks = request.messages.entries().iter().map(|entry| &entry.marks);
    marks
        .map(|marks| marks.group.as_ref()?.token_count)
        .collect()
}

/// The layer around the client of one call has the counter of this call.
#[tokio::test]
async fn test_base_client_per_call_tokenizer_override_without_strategy_annotates_messages() {
    let client = FakeClient::default();
    let asked = counting(&client, 17);
    assert_eq!(counts(&client, &*asked).await, [Some(17), Some(17)]);
}

#[tokio::test]
async fn test_base_client_default_tokenizer_without_strategy_annotates_messages() {
    let client = FakeClient::default();
    let asked = counting(&client, 19);
    assert_eq!(counts(&client, &*asked).await, [Some(19), Some(19)]);
}
