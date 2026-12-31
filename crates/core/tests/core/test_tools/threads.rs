//! Functions that block their thread.

use std::sync::{Arc, Mutex, mpsc};
use std::thread::ThreadId;
use std::time::Duration;

use agent_framework_core::Tool;
use serde_json::json;
use tokio::time::timeout;

use super::{Nothing, call};

const LIMIT: Duration = Duration::from_secs(20);

/// The runtime has one thread. When the tool blocks it, nobody can send the release.
#[tokio::test]
async fn test_invoke_sync_tool_does_not_block_event_loop() {
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let threads = Arc::new(Mutex::new(Vec::<ThreadId>::new()));
    let store = Arc::clone(&threads);
    let tool = Tool::new_blocking("wait_for_release", "", move |_: Nothing| {
        store.lock().unwrap().push(std::thread::current().id());
        let released = wait.lock().unwrap().recv_timeout(LIMIT / 2);
        if released.is_ok() {
            "released"
        } else {
            "timed out"
        }
    });
    let release_soon = async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        release.send(()).unwrap();
    };
    let (text, ()) = timeout(LIMIT, async {
        tokio::join!(call(&tool, json!({})), release_soon)
    })
    .await
    .unwrap();
    assert_eq!(text.unwrap(), "released");
    let threads = threads.lock().unwrap();
    assert_eq!(threads.len(), 1);
    assert_ne!(threads[0], std::thread::current().id());
}

/// A tool of an async function runs on the thread of its caller, also when it never waits.
#[tokio::test]
async fn test_invoke_sync_tool_can_stay_on_event_loop() {
    let threads = Arc::new(Mutex::new(Vec::<ThreadId>::new()));
    let store = Arc::clone(&threads);
    let tool = Tool::new("needs_event_loop", "", move |_: Nothing| {
        store.lock().unwrap().push(std::thread::current().id());
        let runtime = tokio::runtime::Handle::try_current();
        std::future::ready(if runtime.is_ok() { "ok" } else { "no runtime" })
    });
    let text = timeout(LIMIT, call(&tool, json!({}))).await.unwrap();
    assert_eq!(text.unwrap(), "ok");
    assert_eq!(*threads.lock().unwrap(), [std::thread::current().id()]);
}
