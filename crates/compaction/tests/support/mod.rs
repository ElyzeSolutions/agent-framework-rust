//! Messages and small questions that many tests need.

pub mod client;
pub mod logs;

use agent_framework_compaction::{SKILL_CONTEXT_NAME_KEY, SKILL_UNLOAD_SELECTION_KEY, annotate};
use agent_framework_core::transcript::{CharacterEstimate, GroupMark, MessageList};
use agent_framework_core::types::{Arguments, Content, Message, ReasoningContent, Role};
use agent_framework_core::{CompactionStrategy, Turn};
use serde_json::{Value, json};

pub fn user(text: &str) -> Message {
    Message::user(text)
}

pub fn system(text: &str) -> Message {
    Message::system(text)
}

pub fn assistant(text: &str) -> Message {
    Message::assistant(text)
}

pub fn model(contents: Vec<Content>) -> Message {
    Message::new(Role::ASSISTANT, contents)
}

pub fn reasoning(id: &str, text: &str) -> Content {
    let (id, text) = (Some(id.to_owned()), Some(text.to_owned()));
    let content = ReasoningContent {
        id,
        text,
        ..ReasoningContent::default()
    };
    content.into()
}

pub fn call(call_id: &str) -> Message {
    model(vec![Content::function_call(
        call_id,
        "tool",
        r#"{"value":"x"}"#,
    )])
}

pub fn named_call(call_id: &str, name: &str, arguments: Value) -> Message {
    let Value::Object(arguments) = arguments else {
        panic!("arguments are an object")
    };
    model(vec![Content::function_call(
        call_id,
        name,
        Arguments::Map(arguments),
    )])
}

pub fn call_with_result(call_id: &str, result: &str) -> Message {
    let call = Content::function_call(call_id, "tool", r#"{"value":"x"}"#);
    model(vec![call, Content::function_result(call_id, result)])
}

pub fn mcp_call(call_id: &str) -> Content {
    Content::mcp_call(call_id, "test_server", "search", r#"{"query":"x"}"#)
}

pub fn mcp_call_with_result(call_id: &str, output: &str) -> Message {
    let result = Content::mcp_result(call_id, vec![Content::text(output)]);
    model(vec![mcp_call(call_id), result])
}

pub fn reasoning_and_calls(call_ids: &[&str]) -> Message {
    let calls = call_ids
        .iter()
        .map(|id| Content::function_call(*id, "tool", r#"{"value":"x"}"#));
    model(
        std::iter::once(Content::reasoning("thinking"))
            .chain(calls)
            .collect(),
    )
}

pub fn result(call_id: &str, text: &str) -> Message {
    Message::tool(vec![Content::function_result(call_id, text)])
}

pub fn search_call(call_id: &str, query: &str) -> Content {
    let arguments = json!({"queries": [query]}).as_object().cloned().unwrap();
    Content::search_call(call_id, "file_search", arguments)
}

pub fn search_result(call_id: &str) -> Content {
    Content::search_result(call_id, "file_search", json!({"results": []}))
}

pub fn unload_result(call_id: &str, skills: &[&str]) -> Message {
    let text = Content::text("Skills will be unloaded before the next model call.");
    let text = text.with_property(SKILL_UNLOAD_SELECTION_KEY, json!(skills));
    Message::tool(vec![Content::function_result(call_id, vec![text])])
}

pub fn skill_result(call_id: &str, skill: &str, text: &str) -> Message {
    let result = Content::function_result(call_id, text);
    Message::tool(vec![result.with_property(SKILL_CONTEXT_NAME_KEY, skill)])
}

/// A list with groups.
pub fn annotated(messages: Vec<Message>) -> MessageList {
    let mut list = MessageList::from(messages);
    annotate(&mut list, None);
    list
}

/// A list with groups and counts.
pub fn counted(messages: Vec<Message>) -> MessageList {
    let mut list = MessageList::from(messages);
    annotate(&mut list, Some(&CharacterEstimate));
    list
}

pub fn mark(list: &MessageList, place: usize) -> &GroupMark {
    list.entries()[place].marks.group.as_ref().unwrap()
}

pub fn group(list: &MessageList, place: usize) -> &str {
    &mark(list, place).id
}

pub fn is_hidden(list: &MessageList, place: usize) -> bool {
    list.entries()[place].is_excluded()
}

/// For each message whether it is hidden.
pub fn hidden(list: &MessageList) -> Vec<bool> {
    list.entries()
        .iter()
        .map(agent_framework_core::transcript::Entry::is_excluded)
        .collect()
}

pub fn visible(list: &MessageList) -> Vec<Message> {
    list.visible().cloned().collect()
}

pub fn texts(list: &MessageList) -> Vec<String> {
    list.visible().map(Message::text).collect()
}

pub fn ids(list: &MessageList) -> Vec<String> {
    list.entries()
        .iter()
        .map(|entry| entry.message.message_id.clone().unwrap())
        .collect()
}

pub fn has_call(message: &Message, call_id: &str) -> bool {
    let calls = message
        .contents
        .iter()
        .filter_map(Content::as_function_call);
    calls.map(|call| &call.call_id).any(|id| id == call_id)
}

/// Runs a strategy that must not fail.
pub async fn compact(strategy: &dyn CompactionStrategy, list: &mut MessageList) -> bool {
    strategy.compact(list).await.unwrap()
}

/// The mark on a result when a person refused the call.
pub const REJECTED_KEY: &str = "_approval_rejection_result";

/// All messages of the providers of a run.
pub fn messages_of(turn: &Turn) -> Vec<Message> {
    let lists = turn.context().iter();
    lists.flat_map(|(_, messages)| messages).cloned().collect()
}

/// The messages of one provider of a run.
pub fn context_of(turn: &Turn, source: &str) -> Vec<Message> {
    let lists = turn
        .context()
        .iter()
        .filter(|(known, _)| **known == *source);
    lists.flat_map(|(_, messages)| messages).cloned().collect()
}
