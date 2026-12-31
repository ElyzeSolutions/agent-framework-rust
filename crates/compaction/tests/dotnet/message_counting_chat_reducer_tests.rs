use agent_framework_compaction::TruncationStrategy;
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{ErrorKind, Message, Role};

use crate::talk::{compact, texts};

async fn reduced(limit: u64, messages: Vec<Message>) -> MessageList {
    let mut list = MessageList::from(messages);
    let strategy = TruncationStrategy::new(limit, limit).unwrap();
    compact(&strategy, &mut list).await;
    list
}

fn turn_by_turn(texts: &[String]) -> Vec<Message> {
    let role = |number: usize| {
        if number.is_multiple_of(2) {
            Role::USER
        } else {
            Role::ASSISTANT
        }
    };
    let messages = texts.iter().enumerate();
    messages
        .map(|(number, text)| Message {
            role: role(number),
            ..Message::user(text.as_str())
        })
        .collect()
}

#[tokio::test]
async fn reduce_async_respects_target_count() {
    for (target, count, expected) in [(5, 3, 3), (5, 5, 5), (5, 8, 5), (1, 10, 1)] {
        let all: Vec<_> = (0..count)
            .map(|number| format!("Message {number}"))
            .collect();
        let messages = turn_by_turn(&all);
        let list = reduced(target, messages.clone()).await;
        assert_eq!(texts(&list), all[count - expected..]);
        let roles = list.visible().map(|message| &message.role);
        assert!(
            roles.eq(messages[count - expected..]
                .iter()
                .map(|message| &message.role))
        );
    }
}

#[tokio::test]
async fn reduce_async_preserves_first_system_message() {
    let messages = vec![
        Message::system("You are a helpful assistant."),
        Message::user("Hello"),
        Message::assistant("Hi there!"),
        Message::user("How are you?"),
        Message::assistant("I'm doing well, thanks!"),
    ];
    // Python counts the system message too, so the limit is one more than in .NET.
    let list = reduced(3, messages).await;
    let expected = [
        "You are a helpful assistant.",
        "How are you?",
        "I'm doing well, thanks!",
    ];
    assert_eq!(texts(&list), expected);
    let roles: Vec<_> = list.visible().map(|message| message.role.clone()).collect();
    assert_eq!(roles, [Role::SYSTEM, Role::USER, Role::ASSISTANT]);
}

#[tokio::test]
async fn reduce_async_handles_target_count_of_one() {
    let messages = vec![
        Message::system("System"),
        Message::user("First"),
        Message::assistant("Second"),
        Message::user("Third"),
        Message::assistant("Fourth"),
    ];
    for limit in [1, 2] {
        let list = reduced(limit, messages.clone()).await;
        assert_eq!(texts(&list), ["System", "Fourth"]);
    }
}

#[test]
fn constructor_throws_on_invalid_target_count() {
    // The type of the number allows no negative one.
    for (limit, target) in [(0, 0), (0, 1), (1, 0)] {
        let error = TruncationStrategy::new(limit, target).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
}
