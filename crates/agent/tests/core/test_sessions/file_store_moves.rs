//! A session file is replaced in one step, also when the file system refuses for a moment.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_framework_agent::files::MoveFile;
use agent_framework_agent::{FileSessionStore, SessionKey, SessionStore};
use agent_framework_core::Session;
use agent_framework_core::types::{Error, Result};
use tempfile::{TempDir, tempdir};

use super::file_store::names;

/// The waits of Windows.
const WAITS: [Duration; 2] = [Duration::from_millis(10), Duration::from_millis(20)];

/// Refuses the first moves.
#[derive(Clone)]
struct Refuse {
    first: usize,
    waits: &'static [Duration],
    tries: Arc<AtomicUsize>,
}

impl Refuse {
    fn new(first: usize, waits: &'static [Duration]) -> Self {
        let tries = Arc::default();
        Self {
            first,
            waits,
            tries,
        }
    }

    fn tries(&self) -> usize {
        self.tries.load(Ordering::SeqCst)
    }
}

impl MoveFile for Refuse {
    fn move_file(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.tries.fetch_add(1, Ordering::SeqCst) < self.first {
            let denied = io::ErrorKind::PermissionDenied;
            return Err(io::Error::new(denied, "Access is denied"));
        }
        fs::rename(from, to)
    }

    fn waits(&self) -> &[Duration] {
        self.waits
    }
}

fn key() -> SessionKey {
    SessionKey::new("session-1").unwrap()
}

async fn save(folder: &TempDir, id: &str) -> Result<()> {
    let store = FileSessionStore::new(folder).unwrap();
    store.save(&key(), &Session::with_id(id)).await
}

async fn stored(folder: &TempDir) -> String {
    let store = FileSessionStore::new(folder).unwrap();
    let session = store.load(&key()).await.unwrap().unwrap();
    session.id().to_owned()
}

fn is_denied(error: &Error) -> bool {
    let cause = std::error::Error::source(error);
    let cause = cause.and_then(|cause| cause.downcast_ref::<io::Error>());
    cause.is_some_and(|cause| cause.kind() == io::ErrorKind::PermissionDenied)
}

mod test_file_session_store {
    use super::*;

    #[tokio::test]
    async fn test_set_replaces_atomically_without_leaving_temp_files() {
        let folder = tempdir().unwrap();
        save(&folder, "first").await.unwrap();
        save(&folder, "second").await.unwrap();
        assert_eq!(stored(&folder).await, "second");
        assert_eq!(names(folder.path()), ["session-1.json"]);
    }

    #[tokio::test]
    async fn test_set_retries_transient_permission_error_during_atomic_replace() {
        let folder = tempdir().unwrap();
        save(&folder, "first").await.unwrap();
        let mover = Refuse::new(1, &WAITS);
        let store = FileSessionStore::new(&folder).unwrap();
        let store = store.with_mover(mover.clone());
        let session = Session::with_id("second");
        store.save(&key(), &session).await.unwrap();
        assert_eq!(mover.tries(), 2);
        assert_eq!(stored(&folder).await, "second");
        assert_eq!(names(folder.path()), ["session-1.json"]);
    }

    #[tokio::test]
    async fn test_set_retries_three_times_then_preserves_snapshot_on_persistent_permission_error() {
        /// Remembers when each try came.
        struct Clock(Refuse, Arc<Mutex<Vec<Instant>>>);
        impl MoveFile for Clock {
            fn move_file(&self, from: &Path, to: &Path) -> io::Result<()> {
                self.1.lock().unwrap().push(Instant::now());
                self.0.move_file(from, to)
            }
            fn waits(&self) -> &[Duration] {
                self.0.waits()
            }
        }
        let folder = tempdir().unwrap();
        save(&folder, "first").await.unwrap();
        let times: Arc<Mutex<Vec<Instant>>> = Arc::default();
        let mover = Clock(Refuse::new(usize::MAX, &WAITS), Arc::clone(&times));
        let store = FileSessionStore::new(&folder).unwrap().with_mover(mover);
        let error = store.save(&key(), &Session::with_id("second")).await;
        assert!(is_denied(&error.unwrap_err()));
        let times = times.lock().unwrap().clone();
        assert_eq!(times.len(), 3);
        for (pair, wait) in times.windows(2).zip(WAITS) {
            assert!(pair[1] - pair[0] >= wait);
        }
        assert_eq!(names(folder.path()), ["session-1.json"]);
        assert_eq!(stored(&folder).await, "first");
    }

    #[tokio::test]
    async fn test_set_reports_permission_error_without_retrying_off_windows() {
        let folder = tempdir().unwrap();
        save(&folder, "first").await.unwrap();
        let mover = Refuse::new(usize::MAX, &[]);
        let store = FileSessionStore::new(&folder).unwrap();
        let store = store.with_mover(mover.clone());
        let error = store.save(&key(), &Session::with_id("second")).await;
        assert!(is_denied(&error.unwrap_err()));
        assert_eq!(mover.tries(), 1);
        assert_eq!(stored(&folder).await, "first");
    }
}
