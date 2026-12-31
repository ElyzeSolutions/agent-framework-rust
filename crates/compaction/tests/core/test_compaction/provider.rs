use std::sync::Arc;

use agent_framework_compaction::{
    CompactionProvider, SelectiveToolCallCompactionStrategy, SlidingWindowStrategy,
    SummarizationStrategy, ToolResultCompactionStrategy,
};
use agent_framework_core::types::{AgentResponse, Message, Role};
use agent_framework_core::{ContextProvider, Session, Turn};
use serde_json::{Value, json};
use tracing::Level;

use crate::support::client::FakeClient;
use crate::support::logs::{at, logs_of};
use crate::support::{assistant, call, context_of, messages_of, result, system, user};

fn window() -> Arc<SlidingWindowStrategy> {
    Arc::new(SlidingWindowStrategy::new(2).unwrap())
}

fn without_tools() -> Arc<SelectiveToolCallCompactionStrategy> {
    Arc::new(SelectiveToolCallCompactionStrategy::new(0))
}

fn turn_with(source: &str, messages: Vec<Message>) -> Turn {
    let mut turn = Turn::default();
    turn.add_messages(source, messages);
    turn
}

async fn before(provider: &CompactionProvider, turn: &mut Turn) {
    provider.before_run(turn).await.unwrap();
}

/// Ends a run of this session.
async fn after(provider: &CompactionProvider, session: &Session) {
    let mut turn = Turn::default();
    turn.session = session.clone();
    provider
        .after_run(&turn.finish(AgentResponse::default()))
        .await
        .unwrap();
}

fn session_with(key: &str, messages: &[Message]) -> Session {
    let session = Session::new();
    session.set(key, json!({"messages": messages}));
    session
}

fn stored(session: &Session, key: &str) -> Vec<Value> {
    let state = session.get::<Value>(key).unwrap().unwrap();
    state["messages"].as_array().unwrap().clone()
}

fn is_excluded(message: &Value) -> bool {
    message["additional_properties"]["_excluded"] == true
}

fn talk(pairs: usize) -> Vec<Message> {
    let mut messages = vec![system("sys")];
    for number in 1..=pairs {
        messages.extend([
            user(&format!("u{number}")),
            assistant(&format!("a{number}")),
        ]);
    }
    messages
}

fn texts(turn: &Turn) -> Vec<String> {
    messages_of(turn).iter().map(Message::text).collect()
}

#[tokio::test]
async fn test_compaction_provider_compacts_existing_context_messages() {
    let provider = CompactionProvider::new().with_before(window());
    let mut turn = turn_with("history", talk(3));
    before(&provider, &mut turn).await;
    let left = context_of(&turn, "history");
    assert_eq!(left.len(), 3);
    assert_eq!(left[0].role, Role::SYSTEM);
    assert_eq!(left[1].text(), "u3");
    assert_eq!(left[2].text(), "a3");
}

#[tokio::test]
async fn test_compaction_provider_noop_when_no_context_messages() {
    let provider = CompactionProvider::new().with_before(window());
    let mut turn = Turn::default();
    before(&provider, &mut turn).await;
    assert_eq!(turn.context(), []);
}

#[tokio::test]
async fn test_compaction_provider_preserves_messages_from_multiple_sources() {
    let provider = CompactionProvider::new().with_before(window());
    let mut turn = turn_with(
        "history",
        vec![system("sys"), user("old_user"), assistant("old_assistant")],
    );
    turn.add_messages(
        "rag",
        [user("recent_rag_context"), assistant("recent_rag_answer")],
    );
    before(&provider, &mut turn).await;
    assert_eq!(
        texts(&turn),
        ["sys", "recent_rag_context", "recent_rag_answer"]
    );
}

#[test]
fn test_compaction_provider_after_run_compacts_stored_history() {
    let key = "in_memory_history";
    let provider = CompactionProvider::new()
        .with_after(without_tools())
        .with_history_id(key);
    let history = [
        user("old question"),
        assistant("old answer"),
        call("c1"),
        result("c1", "result"),
        assistant("final answer"),
    ];
    let session = session_with(key, &history);

    let ((), lines) = logs_of(after(&provider, &session));

    let stored = stored(&session, key);
    assert_eq!(stored.len(), 5);
    assert_eq!(
        stored.iter().filter(|message| is_excluded(message)).count(),
        2
    );
    let is_answer = |message: &&Value| message["contents"][0]["text"] == "final answer";
    assert!(
        stored
            .iter()
            .find(is_answer)
            .is_some_and(|message| !is_excluded(message))
    );
    let lines = at(&lines, Level::INFO);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].fields["compaction_phase"], "after_run");
    assert_eq!(
        lines[0].fields["compaction_strategy"],
        "SelectiveToolCallCompactionStrategy"
    );
}

#[tokio::test]
async fn test_compaction_provider_after_run_noop_without_history() {
    let key = "in_memory_history";
    let provider = CompactionProvider::new()
        .with_after(window())
        .with_history_id(key);
    let session = Session::new();
    after(&provider, &session).await;
    assert!(!session.contains(key));
}

#[tokio::test]
async fn test_compaction_provider_both_strategies() {
    let provider = CompactionProvider::new()
        .with_before(window())
        .with_after(without_tools())
        .with_history_id("history");
    let mut turn = turn_with("history", talk(2));
    before(&provider, &mut turn).await;
    assert_eq!(messages_of(&turn).len(), 3);

    let session = session_with(
        "history",
        &[user("q"), call("c1"), result("c1", "ok"), assistant("done")],
    );
    after(&provider, &session).await;
    assert_eq!(
        stored(&session, "history")
            .iter()
            .filter(|message| is_excluded(message))
            .count(),
        2
    );
}

#[tokio::test]
async fn test_compaction_provider_none_strategies_are_noop() {
    let provider = CompactionProvider::new();
    let mut turn = turn_with("history", vec![user("hello"), assistant("hi")]);
    before(&provider, &mut turn).await;
    assert_eq!(messages_of(&turn).len(), 2);

    let session = Session::new();
    after(&provider, &session).await;
    assert!(!session.contains("in_memory"));
    assert!(!session.contains("in_memory_history"));
}

#[tokio::test]
async fn test_compaction_provider_before_run_preserves_synthetic_summary_messages() {
    let provider =
        CompactionProvider::new().with_before(Arc::new(ToolResultCompactionStrategy::new(0)));
    let history = vec![
        user("hello"),
        call("c1"),
        result("c1", "sunny, 18C"),
        assistant("final response"),
    ];
    let mut turn = turn_with("history", history);
    before(&provider, &mut turn).await;

    let left = context_of(&turn, "history");
    assert_eq!(left, messages_of(&turn));
    let texts: Vec<_> = left.iter().map(Message::text).collect();
    assert_eq!(
        texts,
        [
            "hello",
            "[Tool results: tool: sunny, 18C]",
            "final response"
        ]
    );
    assert_eq!(left[1].role, Role::ASSISTANT);
}

#[tokio::test]
async fn test_compaction_provider_before_run_preserves_summarization_strategy_messages() {
    let strategy = SummarizationStrategy::new(FakeClient::saying("Summary of conversation"));
    let strategy = strategy.with_target_count(2).unwrap().with_threshold(0);
    let provider = CompactionProvider::new().with_before(Arc::new(strategy));
    let mut turn = turn_with("history", talk(3).split_off(1));
    before(&provider, &mut turn).await;

    let left = context_of(&turn, "history");
    assert_eq!(left, messages_of(&turn));
    let texts: Vec<_> = left.iter().map(Message::text).collect();
    assert_eq!(texts, ["Summary of conversation", "u3", "a3"]);
    assert_eq!(left[0].role, Role::ASSISTANT);
}
