//! A history with the marks of compaction. The other tests of the file are in the compaction crate.

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::Message;
use agent_framework_core::{HistoryStore as _, Session};

use crate::support::{assistant, texts};

/// Saves these messages and loads them again with `history`.
async fn loaded(history: SessionHistory, last: Option<Message>) -> Vec<String> {
    let session = Session::with_id("test");
    let hidden = assistant("a1").with_property("_excluded", true);
    let mut messages = vec![Message::user("u1"), hidden, Message::user("u2")];
    messages.extend(last);
    history.save(&session, &messages).await.unwrap();
    texts(&history.load(&session).await.unwrap())
}

#[tokio::test]
async fn test_in_memory_history_provider_skip_excluded() {
    let history = SessionHistory::new().skip_excluded();
    let loaded = loaded(history, Some(assistant("a2"))).await;
    assert_eq!(loaded, ["u1", "u2", "a2"]);
}

#[tokio::test]
async fn test_in_memory_history_provider_default_loads_all() {
    let loaded = loaded(SessionHistory::new(), None).await;
    assert_eq!(loaded, ["u1", "a1", "u2"]);
}
