use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, ThreadId};
use std::time::Duration;

use agent_framework_duckdb::Connection;
use agent_framework_sql::{Row, Statement};
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::store::VectorStore;

use crate::conftest::start;

/// Needs some time for each statement, and says when it starts.
struct Slow {
    started: mpsc::Sender<()>,
    ended: Arc<AtomicBool>,
    threads: Arc<Mutex<Vec<ThreadId>>>,
}

impl Connection for Slow {
    fn run(&mut self, _: &Statement) -> Result<Vec<Row>> {
        self.threads.lock().unwrap().push(thread::current().id());
        self.started.send(()).unwrap();
        thread::sleep(Duration::from_millis(100));
        self.ended.store(true, Ordering::SeqCst);
        Ok(Vec::new())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn test_io_is_offloaded_serial_and_close_drains_cancelled_work() {
    let (started, starts) = mpsc::channel();
    let (ended, threads) = (
        Arc::<AtomicBool>::default(),
        Arc::<Mutex<Vec<_>>>::default(),
    );
    let (is_ended, all) = (Arc::clone(&ended), Arc::clone(&threads));
    let store = start().opener(move |_, _| {
        Ok(Box::new(Slow {
            started: started.clone(),
            ended: Arc::clone(&ended),
            threads: Arc::clone(&threads),
        }))
    });
    let store = store.build().unwrap();
    let options = JsonMap::new();
    let task = tokio::spawn({
        let store = store.clone();
        async move { store.delete_collection("done", &JsonMap::new()).await }
    });
    let wait = move || starts.recv_timeout(Duration::from_secs(5)).map(|()| starts);
    let starts = tokio::task::spawn_blocking(wait).await.unwrap().unwrap();
    assert!(!is_ended.load(Ordering::SeqCst));
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    // The statement of the caller who is gone comes to its end first.
    store.list_collections(&options).await.unwrap();
    starts.try_recv().unwrap();
    let last = tokio::spawn({
        let store = store.clone();
        async move { store.delete_collection("last", &JsonMap::new()).await }
    });
    let wait = move || starts.recv_timeout(Duration::from_secs(5));
    tokio::task::spawn_blocking(wait).await.unwrap().unwrap();
    is_ended.store(false, Ordering::SeqCst);
    last.abort();
    store.close().await;
    assert!(is_ended.load(Ordering::SeqCst));
    let threads = all.lock().unwrap().clone();
    assert_eq!(threads.len(), 3);
    assert!(threads.iter().all(|id| *id == threads[0]));
    assert_ne!(threads[0], thread::current().id());
    let error = store.list_collections(&options).await.unwrap_err();
    assert!(error.to_string().contains("closed"), "{error}");
}
