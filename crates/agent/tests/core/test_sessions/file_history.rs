//! The history in files.

use std::fs;
use std::path::PathBuf;

use agent_framework_agent::FileHistory;
use agent_framework_core::types::{Content, Message, Result, Role};
use agent_framework_core::{HistoryStore, Session};
use serde_json::Value;
use tempfile::{TempDir, tempdir};

use crate::support::{assistant, run, texts};

/// The history of one session in a new folder.
struct Case {
    folder: TempDir,
    history: FileHistory,
    session: Session,
}

impl Case {
    fn new(id: &str) -> Self {
        let folder = tempdir().unwrap();
        Self {
            history: FileHistory::new(&folder).unwrap(),
            session: Session::with_id(id),
            folder,
        }
    }

    fn path(&self) -> PathBuf {
        self.history.path_of(self.session.id())
    }

    async fn save(&self, messages: &[Message]) {
        self.history.save(&self.session, messages).await.unwrap();
    }

    async fn load(&self) -> Result<Vec<Message>> {
        self.history.load(&self.session).await
    }

    async fn texts(&self) -> Vec<String> {
        texts(&self.load().await.unwrap())
    }

    fn lines(&self) -> Vec<String> {
        let text = fs::read_to_string(self.path()).unwrap();
        text.lines().map(str::to_owned).collect()
    }
}

fn hello() -> [Message; 2] {
    [Message::user("hello"), assistant("hi there")]
}

fn whole() -> Vec<Message> {
    let mut messages = hello().to_vec();
    messages.extend([Message::user("follow-up"), assistant("reply")]);
    messages
}

mod test_file_history_provider {
    use super::*;

    #[tokio::test]
    async fn test_uses_msgspec_json_by_default() {
        let case = Case::new("s1");
        case.save(&[Message::user("h\u{e9}llo")]).await;
        // Text without escapes, as msgspec writes it.
        assert!(case.lines()[0].contains("h\u{e9}llo"));
        assert_eq!(case.texts().await, ["h\u{e9}llo"]);
    }

    #[tokio::test]
    async fn test_save_messages_deduplicates_replayed_transcript() {
        let case = Case::new("replayed-transcript");
        case.save(&hello()).await;
        case.save(&whole()).await;
        let expected = ["hello", "hi there", "follow-up", "reply"];
        assert_eq!(case.texts().await, expected);
    }

    #[tokio::test]
    async fn test_save_messages_reports_an_unreadable_history_record() {
        let case = Case::new("damaged-history");
        case.save(&hello()).await;
        let damaged = format!("{}\n{{not json\n", case.lines()[0]);
        fs::write(case.path(), &damaged).unwrap();
        case.load().await.unwrap_err();
        let saved = case.history.save(&case.session, &whole()).await;
        saved.unwrap_err();
        assert_eq!(fs::read_to_string(case.path()).unwrap(), damaged);
    }

    #[tokio::test]
    async fn test_round_trips_marked_refusal_text() {
        let case = Case::new("refusal-session");
        let refusal =
            Content::text("I cannot help with that.").with_property("model_output_kind", "refusal");
        case.save(&[Message::new(Role::ASSISTANT, vec![refusal.clone()])])
            .await;
        let restored = case.load().await.unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].contents, [refusal]);
        assert_eq!(restored[0].text(), "I cannot help with that.");
    }

    #[tokio::test]
    async fn test_stores_and_loads_messages() {
        let case = Case::new("s1");
        run(case.history.clone(), &case.session, "hello", "hi there").await;
        assert_eq!(case.path().file_name().unwrap(), "s1.jsonl");
        let lines = case.lines();
        assert_eq!(lines.len(), 2);
        for line in lines {
            let json: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(json["type"], "message");
            assert!(json.get("session_id").is_none());
        }
        let loaded = run(case.history.clone(), &case.session, "again", "yes").await;
        assert_eq!(texts(&loaded), ["hello", "hi there"]);
    }

    #[test]
    fn test_creates_storage_directory() {
        let folder = tempdir().unwrap();
        let nested = folder.path().join("nested").join("history");
        let history = FileHistory::new(&nested).unwrap();
        assert!(nested.is_dir());
        let real = nested.canonicalize().unwrap();
        assert_eq!(history.path_of("s1").parent().unwrap(), real);
    }

    #[tokio::test]
    async fn test_uses_encoded_filename_for_unsafe_session_id() {
        let case = Case::new("../unsafe/session");
        case.save(&[Message::user("hello")]).await;
        let path = case.path();
        let folder = case.folder.path().canonicalize().unwrap();
        assert_eq!(path.parent().unwrap(), folder);
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("~session-"));
        assert_eq!(path.extension().unwrap(), "jsonl");
        assert!(path.exists());
        assert_eq!(super::super::file_store::names(&folder), [name]);
    }

    #[tokio::test]
    async fn test_invalid_jsonl_line_raises() {
        let case = Case::new("broken");
        fs::write(case.path(), "{not-json}\n").unwrap();
        let error = case.load().await.unwrap_err().to_string();
        let expected = "Failed to deserialize history line 1";
        assert!(error.contains(expected), "{error}");
    }

    #[tokio::test]
    async fn test_missing_session_file_returns_empty_messages() {
        assert_eq!(Case::new("missing").load().await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn test_none_session_id_uses_default_jsonl_file() {
        // Each session in Rust has an id. A program that comes from Python finds its messages without a session here.
        let mut case = Case::new("default");
        let path = case.history.path_of("");
        assert_eq!(path.file_name().unwrap(), "default.jsonl");
        case.save(&[Message::user("hello")]).await;
        assert!(path.is_file());
        assert_eq!(case.texts().await, ["hello"]);
        case.session = Session::with_id("");
        assert_eq!(case.texts().await.len(), 0);
    }

    #[tokio::test]
    async fn test_non_mapping_jsonl_line_raises() {
        let case = Case::new("non-mapping");
        fs::write(case.path(), "[1, 2, 3]\n").unwrap();
        let error = case.load().await.unwrap_err().to_string();
        let expected = "did not deserialize to a mapping";
        assert!(error.contains(expected), "{error}");
    }

    #[tokio::test]
    async fn test_skip_excluded_omits_excluded_messages() {
        let mut case = Case::new("skip-excluded");
        case.history = case.history.skip_excluded();
        let hidden = assistant("skip").with_property("_excluded", true);
        case.save(&[Message::user("keep"), hidden]).await;
        assert_eq!(case.texts().await, ["keep"]);
        assert_eq!(case.lines().len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_concurrent_writes_for_same_session_are_locked() {
        let case = Case::new("shared-session");
        // Each save has two long messages. Two saves at one time would mix their lines or lose one.
        let saves: Vec<_> = (0..20)
            .map(|number| {
                let (history, session) = (case.history.clone(), case.session.clone());
                let long = "x".repeat(200_000);
                let messages = ["a", "b"].map(|part| assistant(&format!("{number}{part} {long}")));
                tokio::spawn(async move { history.save(&session, &messages).await })
            })
            .collect();
        for save in saves {
            save.await.unwrap().unwrap();
        }
        let texts = case.texts().await;
        let short: Vec<_> = texts
            .iter()
            .map(|text| text.split_once(' ').unwrap().0)
            .collect();
        assert_eq!(short.len(), 40);
        for pair in short.chunks(2) {
            let number = pair[0].strip_suffix('a').unwrap();
            assert_eq!(pair[1], format!("{number}b"));
        }
    }

    #[tokio::test]
    async fn test_save_messages_deduplicates_identical_messages() {
        let case = Case::new("s1");
        for _ in 0..2 {
            case.save(&hello()).await;
            assert_eq!(case.texts().await, ["hello", "hi there"]);
        }
    }

    #[tokio::test]
    async fn test_save_messages_only_appends_new_messages() {
        let case = Case::new("s1");
        let mut messages = hello().to_vec();
        case.save(&messages).await;
        assert_eq!(case.texts().await.len(), 2);
        messages.push(Message::user("how are you?"));
        case.save(&messages).await;
        let expected = ["hello", "hi there", "how are you?"];
        assert_eq!(case.texts().await, expected);
    }

    #[tokio::test]
    async fn test_save_messages_different_roles_same_text_not_deduplicated() {
        let case = Case::new("s1");
        case.save(&[Message::user("ping"), assistant("ping")]).await;
        assert_eq!(case.texts().await, ["ping", "ping"]);
    }

    #[tokio::test]
    async fn test_deduplication_file_integrity() {
        let case = Case::new("s1");
        let mut messages = hello().to_vec();
        case.save(&messages).await;
        assert_eq!(case.lines().len(), 2);
        messages.push(Message::user("follow-up"));
        case.save(&messages).await;
        assert_eq!(case.lines().len(), 3);
    }

    #[tokio::test]
    async fn test_save_messages_preserves_duplicate_content() {
        let case = Case::new("s1");
        case.save(&[Message::user("yes"), Message::user("yes")])
            .await;
        assert_eq!(case.texts().await, ["yes", "yes"]);
    }

    #[tokio::test]
    async fn test_save_messages_preserves_repeated_user_turn_across_saves() {
        let case = Case::new("s1");
        for reply in ["first reply", "second reply"] {
            case.save(&[Message::user("yes"), assistant(reply)]).await;
        }
        let expected = ["yes", "first reply", "yes", "second reply"];
        assert_eq!(case.texts().await, expected);
    }
}
