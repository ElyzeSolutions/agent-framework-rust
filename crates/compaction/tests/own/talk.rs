//! Small conversations and one model call on them.

use std::sync::Arc;

use agent_framework_compaction::{Phase, apply_compaction};
use agent_framework_core::transcript::{Entry, MessageList, Origin, Transcript};
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{Compaction, CompactionStrategy};

pub fn calls(ids: &[&str]) -> Message {
    let call = |id: &&str| Content::function_call(*id, "look", "{}");
    Message::new(Role::ASSISTANT, ids.iter().map(call).collect())
}

pub fn answer(id: &str) -> Message {
    Message::tool(vec![Content::function_result(
        id,
        format!("result of {id}"),
    )])
}

pub fn thought(text: &str) -> Message {
    Message::new(Role::ASSISTANT, vec![Content::reasoning(text)])
}

pub fn run_of(messages: Vec<Message>) -> Transcript {
    let mut run = Transcript::new();
    for message in messages {
        run.push(message, Origin::Input);
    }
    run
}

pub fn with(strategy: impl CompactionStrategy + 'static) -> Compaction {
    Compaction {
        strategy: Some(Arc::new(strategy)),
        tokenizer: None,
    }
}

/// One model call: it compacts its list, and the run learns the decisions.
pub async fn model_call(run: &mut Transcript, compaction: &Compaction) -> MessageList {
    let mut list = run.for_call();
    apply_compaction(&mut list, compaction, Phase::InRun)
        .await
        .unwrap();
    run.apply(list.take_changes());
    list
}

pub fn seen<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Vec<Message> {
    let visible = entries.into_iter().filter(|entry| !entry.is_excluded());
    visible
        .map(|entry| entry.message.as_ref().clone())
        .collect()
}

pub fn texts(list: &MessageList) -> Vec<String> {
    list.visible().map(Message::text).collect()
}

/// The places that the model does not see.
pub fn hidden(entries: &[Entry]) -> Vec<usize> {
    let places = entries.iter().enumerate();
    places
        .filter(|(_, entry)| entry.is_excluded())
        .map(|(place, _)| place)
        .collect()
}
