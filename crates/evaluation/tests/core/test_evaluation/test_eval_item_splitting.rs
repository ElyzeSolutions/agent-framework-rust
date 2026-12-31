//! Where the question of an item ends and its answer starts.

use std::sync::Arc;

use agent_framework_core::Tool;
use agent_framework_core::types::{Content, FunctionResult, Message, Role};
use agent_framework_evaluation::{ConversationSplit, ConversationSplitter, EvalItem};
use serde_json::json;

fn call(name: &str) -> Message {
    Message::new(
        Role::ASSISTANT,
        vec![Content::function_call("m1", name, "{}")],
    )
}

fn result(text: &str) -> Message {
    let result = FunctionResult::new("m1", vec![Content::text(text)]);
    Message::tool(vec![result.into()])
}

fn roles(messages: &[Message]) -> Vec<&str> {
    messages
        .iter()
        .map(|message| message.role.as_str())
        .collect()
}

fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

fn tool(name: &str) -> Tool {
    Tool::declaration(name, "Test", json!({"type": "object", "properties": {}}))
}

fn two_turns() -> Vec<Message> {
    vec![
        Message::user("First"),
        Message::assistant("Response 1"),
        Message::user("Second"),
        Message::assistant("Response 2"),
    ]
}

/// Before the call of the memory, or else after the last message of a person.
fn before_memory(messages: &[Message]) -> usize {
    let calls_memory = |message: &Message| {
        let mut calls = message
            .contents
            .iter()
            .filter_map(Content::as_function_call);
        calls.any(|call| call.name == "retrieve_memory")
    };
    let place = messages.iter().position(calls_memory);
    place.unwrap_or_else(|| ConversationSplit::LastTurn.question_length(messages))
}

#[test]
fn test_split_messages_format() {
    let tool = tool("test");
    let item = EvalItem::new(vec![Message::user("Q"), Message::assistant("Answer")])
        .with_tools([tool.clone()]);
    let (question, answer) = item.split_messages();
    assert_eq!(roles(question), ["user"]);
    assert_eq!(roles(answer), ["assistant"]);
    assert_eq!(item.tools.len(), 1);
    assert!(item.tools[0].is_same(&tool));
}

#[test]
fn test_multiturn_preserves_interleaving() {
    let item = EvalItem::new(vec![
        Message::user("What's the weather?"),
        Message::assistant("It's sunny in Seattle."),
        Message::user("And tomorrow?"),
        call("get_forecast"),
        result("Rain expected"),
        Message::assistant("Rain is expected tomorrow."),
    ]);
    let (question, answer) = item.split_messages();
    assert_eq!(roles(question), ["user", "assistant", "user"]);
    assert_eq!(roles(answer), ["assistant", "tool", "assistant"]);
}

#[test]
fn test_full_split() {
    let item = EvalItem::new(vec![
        Message::user("What's the weather?"),
        Message::assistant("It's 62°F in Seattle."),
        Message::user("And tomorrow?"),
        Message::assistant("Rain is expected tomorrow."),
    ]);
    let (question, answer) = item.split_with(&ConversationSplit::Full);
    assert_eq!(texts(question), ["What's the weather?"]);
    assert_eq!(roles(answer), ["assistant", "user", "assistant"]);
}

#[test]
fn test_full_split_includes_system_message() {
    let item = EvalItem::new(vec![
        Message::system("You are a weather assistant."),
        Message::user("What's the weather?"),
        Message::assistant("It's sunny."),
    ]);
    let (question, answer) = item.split_with(&ConversationSplit::Full);
    assert_eq!(roles(question), ["system", "user"]);
    assert_eq!(roles(answer), ["assistant"]);
}

#[test]
fn test_full_split_puts_tool_interactions_in_response() {
    let item = EvalItem::new(vec![
        Message::user("What's the weather?"),
        call("get_weather"),
        result("62°F"),
        Message::assistant("It's 62°F."),
        Message::user("Thanks!"),
        Message::assistant("You're welcome!"),
    ]);
    let (question, answer) = item.split_with(&ConversationSplit::Full);
    assert_eq!((question.len(), answer.len()), (1, 5));
}

#[test]
fn test_last_turn_is_default() {
    let item = EvalItem::new(two_turns());
    assert_eq!(
        item.split_messages(),
        item.split_with(&ConversationSplit::LastTurn)
    );
    assert_eq!(texts(item.split_messages().1), ["Response 2"]);
}

#[test]
fn test_per_turn_items() {
    let items = EvalItem::per_turn(vec![
        Message::user("What's the weather?"),
        Message::assistant("It's 62°F."),
        Message::user("And tomorrow?"),
        Message::assistant("Rain expected."),
    ]);
    let facts: Vec<_> = items
        .iter()
        .map(|item| (item.query(), item.response(), item.conversation().len()))
        .collect();
    let first = ("What's the weather?".into(), "It's 62°F.".into(), 2);
    let second = "What's the weather? And tomorrow?".into();
    assert_eq!(facts, [first, (second, "Rain expected.".into(), 4)]);
}

#[test]
fn test_per_turn_items_preserve_tools() {
    let tools: Arc<[Tool]> = [tool("get_weather")].into();
    let items = EvalItem::per_turn(vec![
        Message::user("Check weather"),
        call("get_weather"),
        result("sunny"),
        Message::assistant("It's sunny."),
        Message::user("Thanks"),
        Message::assistant("You're welcome!"),
    ]);
    let items: Vec<_> = items
        .into_iter()
        .map(|item| item.with_tools(Arc::clone(&tools)))
        .collect();
    assert_eq!(items.len(), 2);
    assert!(items[0].tools[0].is_same(&tools[0]));
    assert_eq!(items[0].response(), "It's sunny.");
    assert_eq!(items[1].response(), "You're welcome!");
}

#[test]
fn test_per_turn_items_without_user_messages() {
    assert!(EvalItem::per_turn(vec![Message::assistant("Hello")]).is_empty());
}

#[test]
fn test_per_turn_items_single_turn() {
    let items = EvalItem::per_turn(vec![Message::user("Hi"), Message::assistant("Hello!")]);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].query(), "Hi");
    assert_eq!(items[0].response(), "Hello!");
}

#[test]
fn test_custom_splitter_callable() {
    let item = EvalItem::new(vec![
        Message::user("Remember my name is Alice"),
        Message::assistant("Got it, Alice!"),
        Message::user("What's the capital of France?"),
        call("retrieve_memory"),
        result("User name: Alice"),
        Message::assistant("The capital of France is Paris, Alice!"),
    ]);
    let (question, answer) = item.split_with(&before_memory);
    assert_eq!(roles(question), ["user", "assistant", "user"]);
    assert_eq!(roles(answer), ["assistant", "tool", "assistant"]);
}

#[test]
fn test_custom_splitter_fallback() {
    let item = EvalItem::new(vec![
        Message::user("Hello"),
        Message::assistant("Hi there!"),
    ]);
    let (question, answer) = item.split_with(&before_memory);
    assert_eq!(roles(question), ["user"]);
    assert_eq!(roles(answer), ["assistant"]);
}

#[test]
fn test_custom_splitter_lambda() {
    let item = EvalItem::new(two_turns());
    let (question, answer) = item.split_with(&|_: &[Message]| 2);
    assert_eq!((question.len(), answer.len()), (2, 2));
}

#[test]
fn test_item_split_strategy_is_default() {
    let item = EvalItem::new(two_turns()).with_split(ConversationSplit::Full);
    let (question, answer) = item.split_messages();
    assert_eq!(texts(question), ["First"]);
    assert_eq!(answer.len(), 3);
}

#[test]
fn test_explicit_split_overrides_item_strategy() {
    let item = EvalItem::new(two_turns()).with_split(ConversationSplit::Full);
    let (question, answer) = item.split_with(&ConversationSplit::LastTurn);
    assert_eq!(texts(question), ["First", "Response 1", "Second"]);
    assert_eq!(answer.len(), 1);
}

#[test]
fn test_no_split_defaults_to_last_turn() {
    let item = EvalItem::new(vec![Message::user("Hello"), Message::assistant("Hi")]);
    assert!(item.split.is_none());
    assert_eq!(roles(item.split_messages().0), ["user"]);
}
