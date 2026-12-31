use agent_framework_compaction::TruncationStrategy;
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::Message;

use crate::talk::{compact, hidden, hide, reasons, texts};

fn keeping(messages: u64) -> TruncationStrategy {
    TruncationStrategy::new(messages, messages).unwrap()
}

#[tokio::test]
async fn compact_async_trigger_met_excludes_oldest_groups_async() {
    let mut list = MessageList::from(vec![
        Message::user("First"),
        Message::assistant("Response 1"),
        Message::user("Second"),
        Message::assistant("Response 2"),
    ]);
    assert!(compact(&keeping(2), &mut list).await);
    assert_eq!(hidden(&list), [0, 1]);
    // It stops at the target.
    let mut list = MessageList::from(
        texts(&list)
            .into_iter()
            .map(Message::user)
            .collect::<Vec<_>>(),
    );
    assert!(!compact(&keeping(2), &mut list).await);
    assert_eq!(hidden(&list), [0; 0]);
}

#[tokio::test]
async fn compact_async_preserves_system_messages_async() {
    let messages = vec![
        Message::system("You are helpful."),
        Message::user("First"),
        Message::assistant("Response 1"),
        Message::user("Second"),
    ];
    let mut list = MessageList::from(messages.clone());
    assert!(compact(&keeping(1), &mut list).await);
    assert_eq!(texts(&list), ["You are helpful.", "Second"]);
    let mut list = MessageList::from(messages);
    assert!(compact(&keeping(3), &mut list).await);
    assert_eq!(texts(&list), ["You are helpful.", "Response 1", "Second"]);
}

#[tokio::test]
async fn compact_async_skips_pre_excluded_and_system_groups_async() {
    let messages = vec![
        Message::system("System"),
        Message::user("Q1"),
        Message::assistant("A1"),
        Message::user("Q2"),
    ];
    let mut list = MessageList::from(messages.clone());
    hide(&mut list, 1);
    // Three messages are visible, so a limit of three is met.
    assert!(!compact(&keeping(3), &mut list).await);
    assert_eq!(hidden(&list), [1]);
    assert!(compact(&keeping(1), &mut list).await);
    assert_eq!(hidden(&list), [1, 2]);
    assert_eq!(reasons(&list)[1], Some("Test exclusion"));
}

#[tokio::test]
async fn compact_async_sets_exclude_reason_async() {
    let mut list = MessageList::from(vec![Message::user("Old"), Message::user("New")]);
    compact(&keeping(1), &mut list).await;
    assert_eq!(reasons(&list), [Some("truncation"), None]);
}
