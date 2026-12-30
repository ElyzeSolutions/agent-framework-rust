//! Sessions in files.

use std::fs;
use std::path::Path;

use agent_framework_agent::{FileHistory, FileSessionStore, SessionKey, SessionStore};
use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{HistoryStore, Session};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tempfile::tempdir;

use crate::identifiers::COLLIDING;

fn key(id: &str) -> SessionKey {
    SessionKey::new(id).unwrap()
}

/// The names of the files in a folder.
pub fn names(folder: &Path) -> Vec<String> {
    let files = fs::read_dir(folder).unwrap();
    files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect()
}

mod test_file_session_store {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Nested {
        messages: Vec<Message>,
        custom: Vec<Custom>,
    }

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(tag = "type", rename = "registered_session_state")]
    struct Custom {
        value: String,
    }

    #[tokio::test]
    async fn test_round_trips_session_across_store_instances() {
        let folder = tempdir().unwrap();
        let session = Session::with_id("framework-session");
        session.set_service_id(Some(json!({"response_id": "resp-1"})));
        let nested = Nested {
            messages: vec![Message::user("hello")],
            custom: vec![Custom {
                value: "persisted".to_owned(),
            }],
        };
        session.set("nested", nested.clone());

        let key = key("tenant_user-conversation");
        let store = FileSessionStore::new(&folder).unwrap();
        store.save(&key, &session).await.unwrap();
        let store = FileSessionStore::new(&folder).unwrap();
        let restored = store.load(&key).await.unwrap().unwrap();

        assert_eq!(restored.id(), "framework-session");
        let service_id = json!({"response_id": "resp-1"});
        assert_eq!(restored.service_id(), Some(service_id));
        assert_eq!(restored.get("nested").unwrap(), Some(nested));
        assert_eq!(names(folder.path()), ["tenant_user-conversation.json"]);
        let bytes = fs::read(store.path_of(&key).unwrap()).unwrap();
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["version"], "1.0");
    }

    #[tokio::test]
    async fn test_non_finite_state_is_rejected_for_durable_storage() {
        let folder = tempdir().unwrap();
        let store = FileSessionStore::new(&folder).unwrap();
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let session = Session::with_id("float");
            session.set("value", value);
            let error = store.save(&key("float"), &session).await.unwrap_err();
            assert!(error.to_string().contains("finite float"), "{error}");
            assert_eq!(names(folder.path()).len(), 0);
        }
    }

    #[tokio::test]
    async fn test_missing_and_deleted_sessions_return_none() {
        let folder = tempdir().unwrap();
        let store = FileSessionStore::new(&folder).unwrap();
        let key = key("session-1");
        assert!(store.load(&key).await.unwrap().is_none());
        store.save(&key, &Session::new()).await.unwrap();
        store.delete(&key).await.unwrap();
        assert!(store.load(&key).await.unwrap().is_none());
        store.delete(&key).await.unwrap();
    }

    #[tokio::test]
    async fn test_invalid_session_id_raises() {
        let folder = tempdir().unwrap();
        let store = FileSessionStore::new(&folder).unwrap();
        let empty = SessionKey::new("").unwrap_err();
        assert!(empty.to_string().contains("session_id"));

        let key = key(&"x".repeat(129));
        let errors = [
            store.load(&key).await.unwrap_err(),
            store.save(&key, &Session::new()).await.unwrap_err(),
            store.delete(&key).await.unwrap_err(),
        ];
        for error in errors {
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert!(error.to_string().contains("session_id"), "{error}");
        }
    }

    #[tokio::test]
    async fn test_opaque_session_id_round_trips_through_safe_filename() {
        let long = "x".repeat(128);
        let ids = [
            ("two words", true),
            ("tenant/user", true),
            ("session.id", false),
            ("caf\u{e9}", true),
            ("telegram:123:456", true),
            ("CON", true),
            (long.as_str(), false),
        ];
        let folder = tempdir().unwrap();
        let store = FileSessionStore::new(&folder).unwrap();
        for (id, is_encoded) in ids {
            let key = key(id);
            let session = Session::with_id("framework-session");
            store.save(&key, &session).await.unwrap();
            let restored = store.load(&key).await.unwrap().unwrap();
            assert_eq!(restored.id(), "framework-session");
            let path = store.path_of(&key).unwrap();
            assert!(path.is_file(), "{id}");
            assert_eq!(
                path.parent().unwrap(),
                folder.path().canonicalize().unwrap()
            );
            let name = path.file_name().unwrap().to_str().unwrap();
            assert_eq!(name.starts_with("~session-"), is_encoded, "{id}");
        }
    }

    #[tokio::test]
    async fn test_rejects_symlinked_session_file_within_storage_root() {
        let folder = tempdir().unwrap();
        let store = FileSessionStore::new(&folder).unwrap();
        let target = folder.path().join("other-session.json");
        fs::write(&target, "{}").unwrap();
        if link(&target, &folder.path().join("session-1.json")).is_err() {
            return; // Windows can refuse links.
        }
        let error = store.load(&key("session-1")).await.unwrap_err();
        assert!(error.to_string().contains("escaped storage directory"));
        assert!(target.exists());
    }

    #[tokio::test]
    async fn test_reserved_windows_filename_is_encoded() {
        let folder = tempdir().unwrap();
        let history = FileHistory::new(&folder).unwrap();
        for id in ["NUL.txt", "COM\u{b9}", "LPT\u{b2}.log"] {
            let session = Session::with_id(id);
            let messages = [Message::user("hello")];
            history.save(&session, &messages).await.unwrap();
            let path = history.path_of(id);
            let name = path.file_name().unwrap().to_str().unwrap();
            assert!(name.starts_with("~session-"), "{name}");
            assert!(path.is_file());
        }
    }

    #[test]
    fn test_colliding_session_ids_get_distinct_history_files() {
        let folder = tempdir().unwrap();
        let history = FileHistory::new(&folder).unwrap();
        let real = folder.path().canonicalize().unwrap();
        let mut names: Vec<_> = COLLIDING
            .iter()
            .map(|id| {
                let path = history.path_of(id);
                assert_eq!(path.parent().unwrap(), real);
                path.to_str().unwrap().to_lowercase()
            })
            .collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), COLLIDING.len(), "{names:?}");
    }

    #[test]
    fn test_non_ascii_session_ids_are_encoded() {
        let folder = tempdir().unwrap();
        let history = FileHistory::new(&folder).unwrap();
        let [nfc, nfd] = ["caf\u{e9}", "cafe\u{301}"].map(|id| history.path_of(id));
        assert_ne!(nfc, nfd);
        for path in [nfc, nfd] {
            assert!(path.file_name().unwrap().to_str().unwrap().is_ascii());
        }
    }
}

#[cfg(unix)]
fn link(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn link(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}
