//! A strategy that stops leaves nothing half done.

use std::time::Duration;

use agent_framework_compaction::{
    Phase, SummarizationStrategy, ToolResultCompactionStrategy, apply_compaction,
};
use agent_framework_core::transcript::{Change, MessageList};
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, CompactionStrategy};

use crate::client::{FakeClient, failure};
use crate::logs::logs_of;
use crate::talk::{answer, calls, run_of, with};

/// Collapses all calls and then has a problem.
struct Breaks {
    waits_for_ever: bool,
}

impl CompactionStrategy for Breaks {
    fn name(&self) -> &'static str {
        "Breaks"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            assert!(
                ToolResultCompactionStrategy::new(0)
                    .compact(messages)
                    .await?
            );
            messages.push(Message::user("a leftover"));
            if self.waits_for_ever {
                std::future::pending::<()>().await;
            }
            Err(failure())
        })
    }
}

fn used_tool() -> MessageList {
    let mut run = run_of(vec![Message::user("u"), calls(&["c"]), answer("c")]);
    run.entries_mut()[0].marks.exclude("an earlier reason");
    run.for_call()
}

fn assert_unchanged(list: &mut MessageList) {
    let expected = used_tool();
    assert_eq!(list.len(), 3);
    for (entry, old) in list.entries().iter().zip(expected.entries()) {
        assert_eq!(entry.marks, old.marks);
        assert_eq!(entry.message.contents, old.message.contents);
    }
    // The run learns only the ids of the messages.
    let changes = list.take_changes();
    let is_id = |change: &Change| matches!(change, Change::Message { .. });
    assert!(changes.iter().all(is_id), "{changes:?}");
}

#[tokio::test]
async fn an_error_reaches_the_caller_unchanged_and_the_list_is_as_before() {
    let mut list = used_tool();
    let strategy = with(Breaks {
        waits_for_ever: false,
    });
    let error = apply_compaction(&mut list, &strategy, Phase::InRun)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert_eq!(error.message(), failure().message());
    assert_unchanged(&mut list);
}

#[tokio::test]
async fn a_stopped_strategy_leaves_the_list_as_before() {
    let mut list = used_tool();
    let strategy = with(Breaks {
        waits_for_ever: true,
    });
    let work = apply_compaction(&mut list, &strategy, Phase::InRun);
    assert!(
        tokio::time::timeout(Duration::from_millis(20), work)
            .await
            .is_err()
    );
    assert_unchanged(&mut list);
}

#[test]
fn a_cancelled_summary_is_no_failure_of_the_summary() {
    let stop = Error::new(ErrorKind::Cancelled, "stopped");
    let strategy = SummarizationStrategy::new(FakeClient::new(vec![Err(stop)]));
    let strategy = strategy.with_target_count(1).unwrap().with_threshold(0);
    let mut list = MessageList::from(vec![Message::user("a"), Message::assistant("b")]);
    let (answer, lines) = logs_of(strategy.compact(&mut list));
    assert_eq!(answer.unwrap_err().kind(), ErrorKind::Cancelled);
    assert!(lines.is_empty());
    assert_eq!(list.visible().count(), 2);
}
