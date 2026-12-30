use std::sync::Arc;

use agent_framework_compaction::{Phase, apply_compaction, from_groups};
use agent_framework_core::transcript::{GroupKind, GroupMark, MessageList, Origin, Transcript};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, Compaction, CompactionStrategy};
use serde_json::json;

use crate::support::{assistant, visible};

/// A run whose messages have the marks that their properties name.
fn run_of(messages: Vec<Message>) -> Transcript {
    let mut run = Transcript::new();
    for message in messages {
        run.push(message, Origin::Input);
    }
    run
}

#[tokio::test]
async fn test_reconciliation_clears_stale_exclusion_when_only_source_is_annotated() {
    let source = assistant("original")
        .with_property("_group", json!({"_summarized_by_summary_id": "missing"}))
        .with_property("_excluded", true)
        .with_property("_exclude_reason", "summarized");
    let mut run = run_of(vec![source]);
    let mut list = run.for_call();
    assert_eq!(visible(&list), []);

    let nothing = Compaction::new(from_groups("nothing", |_| {}));
    apply_compaction(&mut list, &nothing, Phase::InRun)
        .await
        .unwrap();
    run.apply(list.take_changes());

    let marks = &run.entries()[0].marks;
    assert!(!marks.excluded);
    assert_eq!(marks.exclude_reason, None);
    assert_eq!(marks.group.as_ref().unwrap().summarized_by, None);
}

/// Adds a summary of the message `source` and hides nothing.
struct AddsSummary;

impl CompactionStrategy for AddsSummary {
    fn name(&self) -> &'static str {
        "AddsSummary"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        messages.insert(0, Arc::new(Message::user("summary").with_id("summary")));
        let mut mark = GroupMark::new("group_summary", GroupKind::User, 0, false);
        mark.summary_of_messages = vec!["source".to_owned()];
        messages.entries_mut()[0].marks.group = Some(mark);
        Box::pin(async { Ok(true) })
    }
}

#[tokio::test]
async fn test_reconciliation_inserts_summary_when_only_working_message_is_annotated() {
    let mut run = run_of(vec![assistant("original").with_id("source")]);
    let mut list = run.for_call();

    apply_compaction(&mut list, &Compaction::new(AddsSummary), Phase::InRun)
        .await
        .unwrap();
    run.apply(list.take_changes());

    let texts: Vec<_> = run
        .entries()
        .iter()
        .map(|entry| entry.message.text())
        .collect();
    assert_eq!(texts, ["summary", "original"]);
}
