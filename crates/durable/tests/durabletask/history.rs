//! Helpers for the tests of the conversation: what an agent gets, and what comes back.

use agent_framework_core::types::{AgentResponse, JsonMap, Message, Role};
use agent_framework_durable::SessionState;
use agent_framework_durable::history::{Kept, TurnEnd, load, mark_inputs, save};
use serde_json::{Value, json};

use crate::retention::now;

pub const TURN: &str = "current";

/// The messages that the agent gets.
pub fn loaded(state: &SessionState) -> Vec<Message> {
    load(state).unwrap()
}

pub fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

pub fn loaded_texts(state: &SessionState) -> Vec<String> {
    texts(&loaded(state))
}

/// The own properties of a message, without the marks of this module.
pub fn properties(message: &Message) -> Value {
    let mut properties = message.additional_properties.clone();
    properties.remove("_durable_id");
    properties.into()
}

pub fn end(answer: Option<&AgentResponse>) -> TurnEnd<'_> {
    TurnEnd {
        correlation_id: TURN,
        answer,
        now: now(),
    }
}

/// The agent changes its messages. A second time without a change must have no effect.
pub fn work(state: &mut SessionState, change: impl FnOnce(&mut Vec<Message>)) -> Kept {
    let mut messages = loaded(state);
    change(&mut messages);
    let kept = save(state, &messages, end(None)).unwrap();
    check_quiet(state);
    kept
}

/// A run without news changes nothing, also after a restart.
pub fn check_quiet(state: &SessionState) {
    let json = serde_json::to_string(state.json()).unwrap();
    let mut cold = SessionState::from_json(serde_json::from_str(&json).unwrap()).unwrap();
    let messages = loaded(&cold);
    save(&mut cold, &messages, end(None)).unwrap();
    assert_eq!(&cold, state);
}

/// A whole turn: these inputs, and this answer.
pub fn turn(state: &mut SessionState, mut inputs: Vec<Message>, answer: &AgentResponse) -> Kept {
    let mut messages = loaded(state);
    mark_inputs(&mut inputs);
    messages.extend(inputs);
    messages.extend(answer.messages.iter().cloned());
    save(state, &messages, end(Some(answer))).unwrap()
}

pub fn answer(text: &str) -> AgentResponse {
    AgentResponse {
        messages: vec![Message::assistant(text)],
        ..AgentResponse::default()
    }
}

pub fn message(role: &str, text: &str, id: &str) -> Message {
    let mut message = Message::user(text);
    message.role = Role::from(role.to_owned());
    message.message_id = Some(id.to_owned());
    message
}

/// Marks as compaction writes them: in the group of the message, or directly.
pub fn marks(is_grouped: bool, group: &str, links: &Value) -> JsonMap {
    let mut links = links.as_object().cloned().unwrap_or_default();
    if !is_grouped {
        return links;
    }
    links.insert("id".to_owned(), group.into());
    JsonMap::from_iter([("_group".to_owned(), links.into())])
}

pub fn summary(text: &str, id: &str, covers: &[&str], is_grouped: bool) -> Message {
    let mut summary = message("assistant", text, id);
    let links = json!({"_summary_of_message_ids": covers});
    summary.additional_properties = marks(is_grouped, &format!("group_{id}"), &links);
    summary
}

/// All saved messages.
pub fn rows(state: &SessionState) -> Vec<Value> {
    let messages = state.entries().flat_map(|entry| entry.stored_messages());
    messages
        .map(|message| Value::Object(message.json().clone()))
        .collect()
}

/// The names in the conversation.
pub fn names(state: &SessionState) -> Vec<String> {
    let messages = state.entries().flat_map(|entry| entry.stored_messages());
    messages
        .map(|message| message.history_id().unwrap_or_default().to_owned())
        .collect()
}

/// The marks of each message, by its name.
pub fn saved_marks(state: &SessionState) -> Value {
    let messages = state.entries().flat_map(|entry| entry.stored_messages());
    let marks = messages.map(|message| {
        let marks = message.json().get("extensionData").cloned();
        (
            message.history_id().unwrap_or_default().to_owned(),
            marks.unwrap_or(json!({})),
        )
    });
    Value::Object(marks.collect())
}

pub fn kinds(state: &SessionState) -> Vec<String> {
    state
        .entries()
        .map(|entry| entry.json()["$type"].as_str().unwrap().to_owned())
        .collect()
}

/// The message without the marks of this module.
pub fn plain(mut message: Message) -> Message {
    message.additional_properties.remove("_durable_id");
    message
}
