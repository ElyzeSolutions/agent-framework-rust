use std::sync::Arc;

use agent_framework_compaction::{
    CompactionProvider, Phase, SummarizationStrategy, TruncationStrategy, apply_compaction,
};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{JsonMap, Message};
use agent_framework_core::{Compaction, CompactionStrategy, ContextProvider, Tool, Turn};
use serde_json::json;

use crate::client::FakeClient;
use crate::talk::{Words, texts};

/// A strategy that starts far above each test.
fn lazy() -> Arc<dyn CompactionStrategy> {
    let strategy = TruncationStrategy::new(100_000, 100_000).unwrap();
    Arc::new(strategy.with_tokenizer(Arc::new(Words)))
}

async fn compacted(strategy: Arc<dyn CompactionStrategy>, messages: Vec<Message>) -> MessageList {
    let mut list = MessageList::from(messages);
    let compaction = Compaction {
        strategy: Some(strategy),
        tokenizer: None,
    };
    let outcome = apply_compaction(&mut list, &compaction, Phase::InRun).await;
    assert!(!outcome.unwrap().changed);
    list
}

#[tokio::test]
async fn compact_async_returns_all_messages_when_trigger_does_not_fire_async() {
    let messages = vec![
        Message::user("Q1"),
        Message::assistant("A1"),
        Message::user("Q2"),
    ];
    let list = compacted(lazy(), messages).await;
    assert_eq!(texts(&list), ["Q1", "A1", "Q2"]);
}

#[tokio::test]
async fn compact_async_handles_empty_message_list_async() {
    let client = FakeClient::saying("Short.");
    let summary = SummarizationStrategy::new(Arc::clone(&client) as _)
        .with_target_count(1)
        .unwrap()
        .with_threshold(0);
    let truncation = TruncationStrategy::new(1, 1).unwrap();
    let strategies: [Arc<dyn CompactionStrategy>; 2] = [Arc::new(summary), Arc::new(truncation)];
    for strategy in strategies {
        assert_eq!(compacted(strategy, Vec::new()).await.len(), 0);
    }
    assert_eq!(client.asked().len(), 0);
}

#[tokio::test]
async fn invoking_async_no_compaction_needed_returns_original_messages_async() {
    let provider = CompactionProvider::new().with_before(lazy());
    let mut turn = Turn::default();
    turn.add_messages("history", [Message::user("Hello")]);
    provider.before_run(&mut turn).await.unwrap();
    let [(source, messages)] = turn.context() else {
        panic!("one list of messages")
    };
    assert_eq!(&**source, "history");
    let texts: Vec<_> = messages.iter().map(Message::text).collect();
    assert_eq!(texts, ["Hello"]);
}

#[tokio::test]
async fn invoking_async_preserves_instructions_and_tools_async() {
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema("MyTool", "", schema, |_: JsonMap, _| async { "tool" });
    let provider = CompactionProvider::new().with_before(lazy());
    let mut turn = Turn::default();
    turn.add_messages("history", [Message::user("Hello")]);
    turn.add_instructions("Be helpful");
    turn.add_tool(tool.clone());
    let instructions = turn.instructions.clone();
    provider.before_run(&mut turn).await.unwrap();
    assert_eq!(turn.instructions, instructions);
    assert_eq!(turn.tools.len(), 1);
    assert_eq!(turn.tools[0].name(), "MyTool");
    assert!(Arc::ptr_eq(
        &turn.tools[0].spec().parameters,
        &tool.spec().parameters
    ));
}
