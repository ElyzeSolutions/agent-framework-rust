//! `ValkeyChatHistoryProviderTests.cs`: what a load reads.

use agent_framework_testkit::Logs;
use agent_framework_types::Message;

use crate::support::Fake;
use crate::support::talk::{KEY, builder, history, load, seed, texts};

#[tokio::test]
async fn provide_chat_history_async_malformed_message_logs_warning_and_returns_remaining_history_async()
 {
    let fake = Fake::new().await;
    seed(&fake, &[Message::user("hello")]);
    fake.run(&["RPUSH", KEY, "{secret words", ""]);
    seed(&fake, &[Message::assistant("goodbye")]);
    let logs = Logs::start();
    let messages = load(&history(&fake)).await;
    assert_eq!(texts(&messages), ["hello", "goodbye"]);
    let warnings = logs.warnings();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    let is_good = |text: &String| text.contains("left out") && !text.contains("secret");
    assert!(warnings.iter().all(is_good), "{warnings:?}");
}

#[tokio::test]
async fn provide_chat_history_async_with_max_messages_to_retrieve_uses_range_query_async() {
    let fake = Fake::new().await;
    let all: Vec<_> = (0..8)
        .map(|index| Message::user(index.to_string()))
        .collect();
    seed(&fake, &all);
    let store = builder(&fake).max_loaded(5).build().unwrap();
    assert_eq!(texts(&load(&store).await), ["3", "4", "5", "6", "7"]);
    assert_eq!(fake.texts(""), [format!("LRANGE {KEY} -5 -1")]);
    assert_eq!(fake.list(KEY).len(), 8);
}

/// Redis reads `0 -1` as the whole list.
#[tokio::test]
async fn provide_chat_history_async_with_zero_max_messages_to_retrieve_returns_no_history_async() {
    let fake = Fake::new().await;
    seed(&fake, &[Message::user("hello")]);
    let store = builder(&fake).max_loaded(0).build().unwrap();
    assert_eq!(load(&store).await, []);
    assert_eq!(fake.texts(""), Vec::<String>::new());
}
