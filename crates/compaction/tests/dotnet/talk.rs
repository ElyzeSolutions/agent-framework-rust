//! Small conversations, and what is left of them.

use agent_framework_core::CompactionStrategy;
use agent_framework_core::transcript::{MessageList, Tokenizer};
use agent_framework_core::types::{Content, Message, Role};

/// One token for each word.
pub struct Words;

impl Tokenizer for Words {
    fn count(&self, text: &str) -> u64 {
        text.split_whitespace().count() as u64
    }
}

pub fn model(content: Content) -> Message {
    Message::new(Role::ASSISTANT, vec![content])
}

pub fn thought(text: &str) -> Message {
    model(Content::reasoning(text))
}

pub fn call(id: &str, name: &str) -> Message {
    model(Content::function_call(id, name, "{}"))
}

pub fn result(id: &str, text: &str) -> Message {
    Message::tool(vec![Content::function_result(id, text)])
}

/// A tool message with text and no id of a call.
pub fn tool_text(text: &str) -> Message {
    Message::tool(vec![Content::text(text)])
}

pub fn hide(list: &mut MessageList, place: usize) {
    list.entries_mut()[place].marks.exclude("Test exclusion");
}

pub fn hidden(list: &MessageList) -> Vec<usize> {
    let places = list.entries().iter().enumerate();
    places
        .filter(|(_, entry)| entry.is_excluded())
        .map(|(place, _)| place)
        .collect()
}

pub fn reasons(list: &MessageList) -> Vec<Option<&str>> {
    let entries = list.entries().iter();
    entries
        .map(|entry| entry.marks.exclude_reason.as_deref())
        .collect()
}

pub fn texts(list: &MessageList) -> Vec<String> {
    list.visible().map(Message::text).collect()
}

pub async fn compact(strategy: &dyn CompactionStrategy, list: &mut MessageList) -> bool {
    strategy.compact(list).await.unwrap()
}
