use agent_framework_compaction::ToolResultCompactionStrategy;
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::Message;

use crate::talk::{call, compact, hide, result, texts, tool_text};

#[tokio::test]
async fn compact_async_preserves_system_messages_async() {
    let mut list = MessageList::from(vec![
        Message::system("You are helpful."),
        Message::user("Q1"),
        call("call1", "fn"),
        result("call1", "result"),
        Message::user("Q2"),
    ]);
    assert!(compact(&ToolResultCompactionStrategy::new(0), &mut list).await);
    let left = texts(&list);
    assert_eq!(left.len(), 4);
    assert_eq!(
        [&left[0], &left[1], &left[3]],
        ["You are helpful.", "Q1", "Q2"]
    );
}

#[tokio::test]
async fn compact_async_skips_pre_excluded_and_system_groups_async() {
    let mut list = MessageList::from(vec![
        Message::system("System prompt"),
        Message::user("Q0"),
        call("c1", "fn"),
        tool_text("Result 1"),
        Message::user("Q1"),
    ]);
    hide(&mut list, 4);
    assert!(compact(&ToolResultCompactionStrategy::new(0), &mut list).await);
    let left = texts(&list);
    // The text of the result is not lost, although it names no call.
    let expected = ["System prompt", "Q0", "[Tool results: Result 1]"];
    assert_eq!(left, expected);
    let last = list.entries().last().unwrap();
    assert_eq!(last.marks.exclude_reason.as_deref(), Some("Test exclusion"));
}
