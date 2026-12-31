use agent_framework_compaction::{Groups, ToolResultCompactionStrategy, Trigger};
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

/// A question, a call with a result as text, and the next question.
fn one_call(name: &str, answer: &str) -> MessageList {
    MessageList::from(vec![
        Message::user("Q1"),
        call("c1", name),
        tool_text(answer),
        Message::user("Q2"),
    ])
}

#[tokio::test]
async fn compact_async_compound_trigger_requires_tokens_and_tool_calls_async() {
    let trigger =
        |tokens| Trigger::all([Trigger::tokens_exceed(tokens), Trigger::has_tool_calls()]);
    let strategy = |tokens| ToolResultCompactionStrategy::new(0).when(trigger(tokens));
    assert!(compact(&strategy(0), &mut one_call("fn", "result")).await);
    assert!(!compact(&strategy(999_999), &mut one_call("fn", "result")).await);
}

#[tokio::test]
async fn compact_async_uses_custom_formatter_async() {
    let strategy = ToolResultCompactionStrategy::new(0)
        .with_text(|group| format!("[Collapsed: {} messages]", group.messages().count()));
    let mut list = one_call("get_weather", "Sunny");
    assert!(compact(&strategy, &mut list).await);
    assert_eq!(texts(&list), ["Q1", "[Collapsed: 2 messages]", "Q2"]);
}

#[tokio::test]
async fn compact_async_custom_formatter_can_delegate_to_default_async() {
    let strategy = ToolResultCompactionStrategy::new(0).with_text(|group| {
        let text = ToolResultCompactionStrategy::default_text(group);
        format!("CUSTOM_PREFIX\n{text}")
    });
    let mut list = one_call("fn", "result");
    compact(&strategy, &mut list).await;
    assert_eq!(texts(&list)[1], "CUSTOM_PREFIX\n[Tool results: result]");
}

#[tokio::test]
async fn tool_call_formatter_property_is_null_when_none_provided() {
    // Without a function of the program, the strategy writes the default text.
    let mut list = one_call("fn", "result");
    let expected = {
        let groups = Groups::of(&mut list, None);
        ToolResultCompactionStrategy::default_text(&groups.get(1).unwrap())
    };
    compact(&ToolResultCompactionStrategy::new(0), &mut list).await;
    assert_eq!(texts(&list)[1], expected);
}

#[tokio::test]
async fn tool_call_formatter_property_returns_custom_formatter_when_provided() {
    let strategy = ToolResultCompactionStrategy::new(0)
        .when(Trigger::always())
        .with_text(|_| "custom".to_owned());
    // A copy of the strategy has the same function.
    let copy = strategy.clone();
    for strategy in [strategy, copy] {
        let mut list = one_call("fn", "result");
        compact(&strategy, &mut list).await;
        assert_eq!(texts(&list)[1], "custom");
    }
}
