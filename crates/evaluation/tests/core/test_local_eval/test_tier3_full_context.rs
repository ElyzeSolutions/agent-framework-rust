//! Checks with the whole item.

use super::*;

#[tokio::test]
async fn test_conversation_access() {
    for (count, passes) in [(2, true), (1, false)] {
        let empty = [Role::USER, Role::ASSISTANT].map(|role| Message::new(role, vec![]));
        let item = EvalItem::new(empty.into_iter().take(count).collect());
        let check = Check::new("multi_turn", |item| item.conversation().len() >= 2);
        assert_eq!(run(check, &item).await.passed, passes);
    }
}

#[tokio::test]
async fn test_tools_access() {
    let tool = Tool::declaration("get_weather", "Get weather", json!({}));
    let item = weather_item().with_tools([tool]);
    let check = Check::new("has_tools", |item| !item.tools.is_empty());
    assert!(run(check, &item).await.passed);
}

#[tokio::test]
async fn test_context_access() {
    let check = Check::new("grounded", |item| {
        let context = item.context.as_deref().unwrap_or_default();
        context
            .split(' ')
            .any(|word| item.response().contains(word))
    });
    let item = item_of("Q", "It's sunny").with_context("sunny warm");
    assert!(run(check, &item).await.passed);
}

#[tokio::test]
async fn test_all_params() {
    let check = Check::new("full_check", |item| {
        !item.query().is_empty()
            && !item.response().is_empty()
            && item.expected_output.as_deref() == Some("foo")
            && item.context.as_deref() == Some("bar")
            && item.conversation().len() == 2
            && item.tools.is_empty()
            && item.expected_tool_calls.is_empty()
    });
    let item = weather_item()
        .with_expected_output("foo")
        .with_context("bar");
    assert!(run(check, &item).await.passed);
}
