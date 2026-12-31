use std::sync::Arc;

use agent_framework_compaction::{Phase, TruncationStrategy, apply_compaction, from_groups};
use agent_framework_core::transcript::{GroupKind, MessageList};
use agent_framework_core::types::{Message, Role};
use agent_framework_core::{Compaction, CompactionStrategy};
use tracing::Level;

use crate::support::logs::{at, logs_of};
use crate::support::{assistant, system, user, visible};

async fn apply(
    messages: Vec<Message>,
    strategy: impl CompactionStrategy + 'static,
) -> Vec<Message> {
    let compaction = Compaction {
        strategy: Some(Arc::new(strategy)),
        tokenizer: None,
    };
    let mut list = MessageList::from(messages);
    apply_compaction(&mut list, &compaction, Phase::InRun)
        .await
        .unwrap();
    visible(&list)
}

fn newest_only(limit: u64) -> TruncationStrategy {
    TruncationStrategy::new(limit, 1).unwrap()
}

#[tokio::test]
async fn test_apply_compaction_projects_included_messages_only() {
    let oldest = from_groups("ExcludeOldestNonSystem", |groups| {
        let oldest = groups
            .visible()
            .find(|group| group.kind() != GroupKind::System);
        if let Some(index) = oldest.map(|group| group.index()) {
            groups.exclude(index, "oldest");
        }
    });
    let left = apply(
        vec![system("sys"), user("hello"), assistant("world")],
        oldest,
    )
    .await;
    assert_eq!(left.len(), 2);
    assert_eq!(left[0].role, Role::SYSTEM);
}

#[test]
fn test_apply_compaction_logs_changed_context_without_content() {
    let messages = vec![user("sensitive old request"), user("latest request")];
    let (_, lines) = logs_of(apply(messages, newest_only(1)));

    let lines = at(&lines, Level::INFO);
    assert_eq!(lines.len(), 1);
    let line = lines[0];
    assert_eq!(line.message(), "Compaction applied");
    let field = |name: &str| {
        line.fields
            .get(&format!("compaction_{name}"))
            .map(String::as_str)
    };
    assert_eq!(field("phase"), Some("in_run"));
    assert_eq!(field("strategy"), Some("TruncationStrategy"));
    assert_eq!(field("included_messages_before"), Some("2"));
    assert_eq!(field("included_messages_after"), Some("1"));
    assert_eq!(field("included_tokens_before"), None);
    assert_eq!(field("included_tokens_after"), None);
    assert!(!line.fields.values().any(|value| value.contains("request")));

    let (_, lines) = logs_of(apply(vec![user("request")], newest_only(2)));
    assert_eq!(lines.len(), 0);
}
