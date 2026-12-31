//! Histories and messages for the tests.

use agent_framework_core::{HistoryStore, Session};
use agent_framework_redis::{RedisHistory, RedisHistoryBuilder};
use agent_framework_types::{Content, Message, Role};

use crate::support::Fake;

pub fn builder(fake: &Fake) -> RedisHistoryBuilder {
    let builder = RedisHistory::builder(fake.connection());
    builder.source_id("mem").application_id("test-app")
}

pub fn history(fake: &Fake) -> RedisHistory {
    builder(fake).build().unwrap()
}

/// A history that keeps so many messages.
pub fn keeping(fake: &Fake, count: usize) -> RedisHistory {
    builder(fake).max_messages(count).build().unwrap()
}

pub fn s1() -> Session {
    Session::with_id("s1")
}

/// The key of the session `s1`.
pub const KEY: &str = "chat_messages|v2|~none|test-app|~none|mem|s1";

/// Puts messages into the list of the session `s1`, in the form of Python.
pub fn seed(fake: &Fake, messages: &[Message]) {
    for message in messages {
        fake.run(&["RPUSH", KEY, &serde_json::to_string(message).unwrap()]);
    }
    fake.forget_commands();
}

pub async fn save(store: &RedisHistory, messages: &[Message]) {
    store.save(&s1(), messages).await.unwrap();
}

pub async fn load(store: &RedisHistory) -> Vec<Message> {
    store.load(&s1()).await.unwrap()
}

pub fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

pub fn call_of(id: &str) -> Content {
    Content::function_call(id, "f", "{}")
}

pub fn calls(id: &str) -> Message {
    Message::new(Role::ASSISTANT, vec![call_of(id)])
}

pub fn answers(id: &str, text: &str) -> Message {
    Message::tool(vec![Content::function_result(id, text)])
}

pub fn asks(id: &str) -> Content {
    Content::approval_request(id, call_of(id))
}

pub fn approves(id: &str) -> Message {
    let answer = Content::approval_response(id, true, Some(call_of(id)));
    Message::new(Role::USER, vec![answer])
}

/// Two calls in one message, and a person must approve both.
pub fn batch() -> Message {
    let contents = vec![call_of("c1"), call_of("c2"), asks("c1"), asks("c2")];
    Message::new(Role::ASSISTANT, contents)
}
