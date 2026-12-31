use std::sync::Arc;

use agent_framework_compaction::{
    CompactionProvider, SummarizationStrategy, ToolResultCompactionStrategy,
};
use agent_framework_core::types::Message;
use agent_framework_core::{CompactionStrategy, ContextProvider, Turn};
use serde_json::{Value, json};

use crate::support::client::FakeClient;
use crate::support::{
    annotated, assistant, call, call_with_result, compact, context_of, result, user, visible,
};

const SUMMARY: &str = "Summary of conversation";

/// Keeps one message.
fn summarizing() -> SummarizationStrategy {
    let strategy = SummarizationStrategy::new(FakeClient::saying(SUMMARY));
    strategy.with_target_count(1).unwrap().with_threshold(0)
}

/// Says that the message has text of these sessions.
fn from(message: Message, sessions: &[&str]) -> Message {
    message.with_property(
        "_attribution",
        json!({"source_id": "history", "origin_session_ids": sessions}),
    )
}

fn origins(message: &Message) -> Option<&Value> {
    message
        .additional_properties
        .get("_attribution")?
        .get("origin_session_ids")
}

/// Four messages with these sessions. The summary covers the first three.
fn talk(sessions: [&[&str]; 4]) -> Vec<Message> {
    let texts = [
        user("msg1"),
        assistant("resp1"),
        user("msg2"),
        assistant("resp2"),
    ];
    let messages = texts.into_iter().zip(sessions).enumerate();
    let message = |(index, (message, sessions)): (usize, (Message, _))| Message {
        message_id: Some(format!("msg{}", index + 1)),
        ..from(message, sessions)
    };
    messages.map(message).collect()
}

fn only(messages: Vec<Message>, is_summary: impl Fn(&Message) -> bool) -> Message {
    let mut found: Vec<_> = messages.into_iter().filter(is_summary).collect();
    assert_eq!(found.len(), 1);
    found.remove(0)
}

/// The summary that a strategy makes of a list.
async fn summary(
    strategy: impl CompactionStrategy,
    prefix: &str,
    messages: Vec<Message>,
) -> Message {
    let mut list = annotated(messages);
    assert!(compact(&strategy, &mut list).await);
    only(visible(&list), |message| {
        message.message_id.as_ref().unwrap().starts_with(prefix)
    })
}

/// The summary in the context of a run.
async fn loaded(
    strategy: impl CompactionStrategy + 'static,
    start: &str,
    messages: Vec<Message>,
) -> Message {
    let mut turn = Turn::default();
    turn.add_messages("history", messages);
    let provider = CompactionProvider::new().with_before(Arc::new(strategy));
    provider.before_run(&mut turn).await.unwrap();
    only(context_of(&turn, "history"), |message| {
        message.text().starts_with(start)
    })
}

#[tokio::test]
async fn test_compaction_provider_preserves_attribution_on_synthetic_summaries() {
    let messages = vec![
        from(user("first message"), &["session-prior-1"]),
        from(assistant("first response"), &["session-prior-2"]),
        user("second message"),
        assistant("second response"),
    ];
    let summary = loaded(summarizing(), SUMMARY, messages).await;
    assert_eq!(
        origins(&summary),
        Some(&json!(["session-prior-1", "session-prior-2"]))
    );
}

#[tokio::test]
async fn test_compaction_provider_preserves_attribution_on_tool_result_summaries() {
    let messages = vec![
        user("hello"),
        call("c1"),
        from(result("c1", "sunny, 18C"), &["session-prior"]),
        assistant("final response"),
    ];
    let summary = loaded(
        ToolResultCompactionStrategy::new(0),
        "[Tool results",
        messages,
    )
    .await;
    assert_eq!(origins(&summary), Some(&json!(["session-prior"])));
}

#[tokio::test]
async fn test_compaction_provider_deduplicates_origin_session_ids() {
    let summary = loaded(summarizing(), SUMMARY, talk([&["session-prior"]; 4])).await;
    assert_eq!(origins(&summary), Some(&json!(["session-prior"])));
}

#[tokio::test]
async fn test_compaction_provider_no_attribution_when_sources_have_none() {
    let summary = loaded(
        summarizing(),
        SUMMARY,
        vec![user("msg1"), assistant("resp1")],
    )
    .await;
    assert_eq!(origins(&summary), None);
}

#[tokio::test]
async fn test_summarization_strategy_preserves_attribution_with_message_id_none() {
    let messages = vec![
        from(user("msg1"), &["session-prior-1"]),
        from(assistant("resp1"), &["session-prior-2"]),
        from(user("msg2"), &["session-current"]),
    ];
    assert!(messages.iter().all(|message| message.message_id.is_none()));
    let summary = summary(summarizing(), "summary_", messages).await;
    assert_eq!(
        origins(&summary),
        Some(&json!(["session-prior-1", "session-prior-2"]))
    );
}

#[tokio::test]
async fn test_tool_result_compaction_strategy_preserves_attribution_with_message_id_none() {
    let messages = vec![from(
        call_with_result("call1", "result1"),
        &["session-prior"],
    )];
    let strategy = ToolResultCompactionStrategy::new(0);
    let summary = summary(strategy, "tool_summary_", messages).await;
    assert_eq!(origins(&summary), Some(&json!(["session-prior"])));
}

#[tokio::test]
async fn test_summarization_strategy_aggregates_multiple_origins() {
    let messages = talk([
        &["session-A"],
        &["session-B"],
        &["session-C"],
        &["session-D"],
    ]);
    let summary = summary(summarizing(), "summary_", messages).await;
    assert_eq!(
        origins(&summary),
        Some(&json!(["session-A", "session-B", "session-C"]))
    );
}

#[tokio::test]
async fn test_summarization_strategy_deduplicates_duplicate_origins() {
    let messages = talk([
        &["session-A", "session-B"],
        &["session-B", "session-C"],
        &["session-A"],
        &["session-D"],
    ]);
    let summary = summary(summarizing(), "summary_", messages).await;
    assert_eq!(
        origins(&summary),
        Some(&json!(["session-A", "session-B", "session-C"]))
    );
}

#[tokio::test]
async fn test_summarization_strategy_mixed_message_id_presence() {
    let mut messages = talk([
        &["session-A"],
        &["session-B"],
        &["session-C"],
        &["session-D"],
    ]);
    messages[1].message_id = None;
    let summary = summary(summarizing(), "summary_", messages).await;
    assert_eq!(
        origins(&summary),
        Some(&json!(["session-A", "session-B", "session-C"]))
    );
}

#[tokio::test]
async fn test_summarization_strategy_preserves_ordering_of_origins() {
    let messages = talk([
        &["session-Z", "session-A"],
        &["session-B"],
        &["session-A"],
        &["session-D"],
    ]);
    let summary = summary(summarizing(), "summary_", messages).await;
    assert_eq!(
        origins(&summary),
        Some(&json!(["session-Z", "session-A", "session-B"]))
    );
}

#[tokio::test]
async fn test_compaction_provider_synthetic_summary_retention_after_fix() {
    let mut messages = talk([&["session-prior"]; 4]);
    messages.truncate(2);
    let summary = loaded(summarizing(), SUMMARY, messages).await;
    assert_eq!(origins(&summary), Some(&json!(["session-prior"])));
}
