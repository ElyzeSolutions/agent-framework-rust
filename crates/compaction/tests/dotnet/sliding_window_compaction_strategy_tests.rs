use agent_framework_compaction::SlidingWindowStrategy;
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::Message;

use crate::talk::{compact, hidden, hide};

#[tokio::test]
async fn compact_async_trigger_not_met_returns_false_async() {
    let messages = ["Q1", "Q2", "Q3"].map(Message::user).to_vec();
    let mut list = MessageList::from(messages);
    let strategy = SlidingWindowStrategy::new(99).unwrap();
    assert!(!compact(&strategy, &mut list).await);
    assert_eq!(hidden(&list), [0; 0]);
}

#[tokio::test]
async fn compact_async_skips_excluded_and_system_groups_in_enumeration_async() {
    let messages = vec![
        Message::system("System prompt"),
        Message::user("Q1"),
        Message::assistant("A1"),
        Message::user("Q2"),
    ];
    let strategy = SlidingWindowStrategy::new(1).unwrap();
    let mut list = MessageList::from(messages.clone());
    hide(&mut list, 1);
    assert!(compact(&strategy, &mut list).await);
    assert_eq!(hidden(&list), [1, 2]);

    // The newest message is hidden already, so the one before it has the place in the window.
    let mut list = MessageList::from(messages);
    hide(&mut list, 3);
    assert!(compact(&strategy, &mut list).await);
    assert_eq!(hidden(&list), [1, 3]);
}
