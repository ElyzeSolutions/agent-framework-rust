use agent_framework_compaction::{SlidingWindowStrategy, Trigger};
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

#[tokio::test]
async fn compact_async_minimum_preserved_stops_compaction_async() {
    let talk = || {
        let turn = |number| {
            [
                Message::user(format!("Q{number}")),
                Message::assistant(format!("A{number}")),
            ]
        };
        MessageList::from((1..=3).flat_map(turn).collect::<Vec<_>>())
    };
    // The target never says stop, but the last two turns are safe.
    let strategy = SlidingWindowStrategy::turns(2)
        .unwrap()
        .when(Trigger::turns_exceed(1))
        .until(Trigger::never());
    let mut list = talk();
    assert!(compact(&strategy, &mut list).await);
    assert_eq!(hidden(&list), [0, 1]);
    // A target that is reached sooner stops sooner, and it never cuts a turn.
    let strategy = SlidingWindowStrategy::turns(1)
        .unwrap()
        .until(Trigger::messages_exceed(5));
    let mut list = talk();
    assert!(!compact(&strategy, &mut list).await);
    let strategy = SlidingWindowStrategy::turns(1)
        .unwrap()
        .when(Trigger::messages_exceed(5));
    assert!(compact(&strategy, &mut list).await);
    assert_eq!(hidden(&list), [0, 1]);
}
