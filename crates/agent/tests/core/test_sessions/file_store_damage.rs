//! Session files that cannot be read.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::files::MoveFile;
use agent_framework_agent::{FileSessionStore, SessionKey, SessionStore};
use agent_framework_core::Session;
use agent_framework_core::types::{ErrorKind, Message};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

use super::file_store::names;
use crate::logs::logs_of;

fn key(id: &str) -> SessionKey {
    SessionKey::new(id).unwrap()
}

/// Loads a corrupt session, and checks that it went aside.
async fn load_corrupt(store: &FileSessionStore, id: &str) {
    let path = store.path_of(&key(id)).unwrap();
    fs::write(&path, "{not-json").unwrap();
    let error = store.load(&key(id)).await.unwrap_err().to_string();
    let aside = error.find("quarantined");
    assert!(aside < error.find("retry") && aside.is_some(), "{error}");
    assert!(!path.exists());
}

fn is_corrupt(name: &str) -> bool {
    name.starts_with('.') && name.ends_with(".corrupt")
}

/// The file system of old versions of Windows.
struct ShortPaths;

impl MoveFile for ShortPaths {
    fn move_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        if to.as_os_str().len() >= 260 {
            return Err(io::ErrorKind::NotFound.into());
        }
        fs::rename(from, to)
    }
}

/// A folder in `root` whose path has this length. `None` when the path of `root` is too long for it.
fn deep_folder(root: &TempDir, length: usize) -> Option<FileSessionStore> {
    let root = root.path().canonicalize().unwrap();
    let missing = length.checked_sub(root.as_os_str().len() + 1)?;
    let folder = root.join("d".repeat(missing));
    if missing == 0 || fs::create_dir(&folder).is_err() {
        return None;
    }
    assert_eq!(folder.as_os_str().len(), length);
    Some(FileSessionStore::new(folder).unwrap())
}

fn snapshot(more: Value) -> Value {
    let mut file = json!({
        "type": "session",
        "version": "1.0",
        "session_id": "session-1",
        "service_session_id": null,
        "state": {},
    });
    let Value::Object(more) = more else { panic!() };
    file.as_object_mut().unwrap().extend(more);
    file
}

/// A store with one session file.
fn with_file(file: &Value) -> (TempDir, FileSessionStore) {
    let folder = tempdir().unwrap();
    let store = FileSessionStore::new(&folder).unwrap();
    let path = store.path_of(&key("session-1")).unwrap();
    fs::write(path, file.to_string()).unwrap();
    (folder, store)
}

mod test_file_session_store {
    use super::*;

    #[tokio::test]
    async fn test_corrupt_session_file_is_quarantined_and_retry_returns_none() {
        let folder = tempdir().unwrap();
        let store = FileSessionStore::new(&folder).unwrap();
        load_corrupt(&store, "session-1").await;
        let names = names(folder.path());
        assert!(names.len() == 1 && is_corrupt(&names[0]), "{names:?}");
        assert!(store.load(&key("session-1")).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_corrupt_quarantine_name_does_not_grow_with_the_session_id() {
        let folder = tempdir().unwrap();
        let store = FileSessionStore::new(&folder).unwrap();
        load_corrupt(&store, &"x".repeat(128)).await;
        let names = names(folder.path());
        assert!(names.len() == 1 && is_corrupt(&names[0]), "{names:?}");
        assert!(names[0].len() <= 41);
    }

    #[test]
    fn test_corrupt_quarantine_logs_the_snapshot_path() {
        let folder = tempdir().unwrap();
        let store = FileSessionStore::new(&folder).unwrap();
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.build().unwrap();
        let load = || runtime.block_on(load_corrupt(&store, "session-1"));
        let ((), lines) = logs_of(load);
        let is_about = |line: &String| line.starts_with("WARN") && line.contains("session-1.json");
        let count = lines.iter().filter(|line| is_about(line)).count();
        assert_eq!(count, 1, "{lines:?}");
        assert!(lines.iter().any(|line| line.contains(".corrupt")));
    }

    #[tokio::test]
    async fn test_corrupt_quarantine_survives_legacy_windows_max_path() {
        let folder = tempdir().unwrap();
        let id = "x".repeat(128);
        // The path of the session file has 253 letters.
        let Some(store) = deep_folder(&folder, 253 - "/.json".len() - id.len()) else {
            return;
        };
        let store = store.with_mover(ShortPaths);
        let path = store.path_of(&key(&id)).unwrap();
        assert_eq!(path.as_os_str().len(), 253);
        load_corrupt(&store, &id).await;
        let names = names(path.parent().unwrap());
        assert!(names.len() == 1 && is_corrupt(&names[0]), "{names:?}");
    }

    #[tokio::test]
    async fn test_corrupt_quarantine_short_id_at_deep_root_does_not_regress() {
        let folder = tempdir().unwrap();
        let Some(store) = deep_folder(&folder, 206) else {
            return;
        };
        let store = store.with_mover(ShortPaths);
        load_corrupt(&store, "x").await;
        let path = store.path_of(&key("x")).unwrap();
        let folder = path.parent().unwrap();
        let names = names(folder);
        assert!(names.len() == 1 && is_corrupt(&names[0]), "{names:?}");
        assert!(folder.join(&names[0]).as_os_str().len() < 260);
    }

    #[tokio::test]
    async fn test_invalid_registered_payload_preserves_snapshot() {
        #[derive(Debug, Clone, Serialize, Deserialize)]
        struct Registered {
            value: String,
        }
        let value = json!({"type": "registered_session_state"});
        let (folder, store) = with_file(&snapshot(json!({"state": {"value": value}})));
        // The error comes when somebody wants the type. What nobody reads stays as it is.
        let session = store.load(&key("session-1")).await.unwrap().unwrap();
        let error = session.get::<Registered>("value").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);
        assert_eq!(names(folder.path()), ["session-1.json"]);
    }

    #[tokio::test]
    async fn test_registered_decoder_attribute_error_preserves_snapshot() {
        let value = json!({"type": "message", "role": "user", "contents": [123]});
        let (folder, store) = with_file(&snapshot(json!({"state": {"value": value}})));
        let session = store.load(&key("session-1")).await.unwrap().unwrap();
        let error = session.get::<Message>("value").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Storage);
        assert_eq!(names(folder.path()), ["session-1.json"]);
    }

    #[tokio::test]
    async fn test_unsupported_snapshot_version_preserves_snapshot() {
        let (folder, store) = with_file(&snapshot(json!({"version": "1.1"})));
        let error = store.load(&key("session-1")).await.unwrap_err();
        let text = "Unsupported session snapshot version '1.1'";
        assert!(error.to_string().contains(text), "{error}");
        assert_eq!(names(folder.path()), ["session-1.json"]);
    }

    #[tokio::test]
    async fn test_invalid_snapshot_schema_preserves_snapshot() {
        let (folder, store) = with_file(&snapshot(json!({"session_id": 123})));
        let error = store.load(&key("session-1")).await.unwrap_err();
        assert!(error.to_string().contains("invalid schema"), "{error}");
        assert_eq!(names(folder.path()), ["session-1.json"]);
    }

    /// Says when the move begins, and waits for the test.
    struct Wait {
        began: Sender<()>,
        go: Arc<Mutex<Receiver<()>>>,
    }

    impl MoveFile for Wait {
        fn move_file(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.began.send(()).unwrap();
            let go = self.go.lock().unwrap();
            go.recv_timeout(Duration::from_secs(5)).unwrap();
            fs::rename(from, to)
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn test_corrupt_quarantine_does_not_remove_concurrent_replacement() {
        let folder = tempdir().unwrap();
        let writer = FileSessionStore::new(&folder).unwrap();
        let path = writer.path_of(&key("session-1")).unwrap();
        fs::write(path, "{not-json").unwrap();
        let (began, has_begun) = channel();
        let (go, wait) = channel();
        let go_on = Arc::new(Mutex::new(wait));
        let reader = writer.clone().with_mover(Wait { began, go: go_on });

        let read = tokio::spawn(async move { reader.load(&key("session-1")).await });
        let wait = move || has_begun.recv_timeout(Duration::from_secs(5));
        tokio::task::spawn_blocking(wait).await.unwrap().unwrap();
        let store = writer.clone();
        let write = tokio::spawn(async move {
            let new = Session::with_id("replacement");
            store.save(&key("session-1"), &new).await
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!write.is_finished());
        go.send(()).unwrap();

        let error = read.await.unwrap().unwrap_err();
        assert!(error.to_string().contains("quarantined"), "{error}");
        write.await.unwrap().unwrap();
        let session = writer.load(&key("session-1")).await.unwrap().unwrap();
        assert_eq!(session.id(), "replacement");
    }
}
