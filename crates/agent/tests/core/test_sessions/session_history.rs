//! The history in the session.

use agent_framework_agent::SessionHistory;
use agent_framework_core::types::Message;
use agent_framework_core::{HistoryStore, Session};
use serde::{Deserialize, Serialize};

use crate::support::{assistant, run, texts, turn};

/// The state of the history, as a program can read it.
#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    messages: Vec<Message>,
}

fn stored(session: &Session) -> Vec<String> {
    let saved: Saved = session.get("in_memory").unwrap().unwrap();
    texts(&saved.messages)
}

/// Saves these lists, and gives what is stored after each of them.
async fn save_all<const N: usize>(lists: [&[Message]; N]) -> [Vec<String>; N] {
    let session = Session::with_id("s1");
    let mut after = Vec::new();
    for list in lists {
        SessionHistory::new().save(&session, list).await.unwrap();
        after.push(stored(&session));
    }
    after.try_into().unwrap()
}

mod test_in_memory_history_provider {
    use super::*;

    #[tokio::test]
    async fn test_empty_state_returns_no_messages() {
        let loaded = run(SessionHistory::new(), &Session::new(), "hello", "hi").await;
        assert_eq!(loaded.len(), 0);
    }

    #[tokio::test]
    async fn test_stores_and_loads_messages() {
        let session = Session::new();
        run(SessionHistory::new(), &session, "hello", "hi there").await;
        let loaded = run(SessionHistory::new(), &session, "again", "yes").await;
        assert_eq!(texts(&loaded), ["hello", "hi there"]);
    }

    #[tokio::test]
    async fn test_state_is_serializable() {
        let session = Session::new();
        run(SessionHistory::new(), &session, "test", "reply").await;
        let text = serde_json::to_string(&session).unwrap();
        let again: Session = serde_json::from_str(&text).unwrap();
        assert_eq!(stored(&again), ["test", "reply"]);
    }

    #[test]
    fn test_source_id_attribution() {
        let history = SessionHistory::with_id("custom-source");
        assert_eq!(history.id(), "custom-source");
        let mut turn = turn(&Session::with_id("s1"), &[]);
        turn.add_messages("custom-source", [Message::user("test")]);
        assert_eq!(&*turn.context()[0].0, "custom-source");
    }

    #[tokio::test]
    async fn test_save_messages_deduplicates_identical_messages() {
        let list = [Message::user("hello"), assistant("hi there")];
        let [first, second] = save_all([&list, &list]).await;
        assert_eq!(first.len(), 2);
        assert_eq!(second, first);
    }

    #[tokio::test]
    async fn test_save_messages_only_appends_new_messages() {
        let list = [
            Message::user("hello"),
            assistant("hi there"),
            Message::user("how are you?"),
        ];
        let [first, second] = save_all([&list[..2], &list]).await;
        assert_eq!(first.len(), 2);
        assert_eq!(second, ["hello", "hi there", "how are you?"]);
    }

    #[tokio::test]
    async fn test_save_messages_different_roles_same_text_not_deduplicated() {
        let [stored] = save_all([&[Message::user("ping"), assistant("ping")]]).await;
        assert_eq!(stored, ["ping", "ping"]);
    }

    #[tokio::test]
    async fn test_save_messages_deduplication_with_none_state() {
        // A new session has no state for the history.
        let [stored] = save_all([&[Message::user("hello")]]).await;
        assert_eq!(stored, ["hello"]);
    }

    #[tokio::test]
    async fn test_full_loop_does_not_grow_superlinearly() {
        let session = Session::new();
        run(SessionHistory::new(), &session, "turn 1", "reply 1").await;
        run(SessionHistory::new(), &session, "turn 2", "reply 2").await;
        let expected = ["turn 1", "reply 1", "turn 2", "reply 2"];
        assert_eq!(stored(&session), expected);
    }

    #[tokio::test]
    async fn test_save_messages_preserves_duplicate_content() {
        let [stored] = save_all([&[Message::user("yes"), Message::user("yes")]]).await;
        assert_eq!(stored, ["yes", "yes"]);
    }

    #[tokio::test]
    async fn test_save_messages_preserves_repeated_user_turn_across_saves() {
        let [_, stored] = save_all([
            &[Message::user("yes"), assistant("first reply")],
            &[Message::user("yes"), assistant("second reply")],
        ])
        .await;
        assert_eq!(stored, ["yes", "first reply", "yes", "second reply"]);
    }

    #[tokio::test]
    async fn test_save_messages_handles_replayed_transcript_with_duplicates() {
        let list = ["A", "B", "C", "B", "D"].map(Message::user);
        let [first, second] = save_all([&list[1..2], &list]).await;
        assert_eq!(first, ["B"]);
        assert_eq!(second, ["B", "C", "B", "D"]);
    }
}
