//! `FoundryMemoryProviderTests.cs`: what the model and the log get, and the wait for an update.

use std::time::Duration;

use agent_framework_core::Session;
use agent_framework_core::types::{Message, Role};
use agent_framework_testkit::Logs;
use http::Method;
use serde_json::{Value, json};

use crate::memories::{Store, added, after, before, found, state};
use crate::requests::run;

const SOON: Duration = Duration::from_millis(1);

fn question() -> Vec<Message> {
    vec![Message::user("What do I prefer?")]
}

/// A store with one update that is on its way, and with these next answers.
fn pending(answers: impl IntoIterator<Item = Value>) -> (Store, Session) {
    let update = json!({"update_id": "update/1", "status": "queued"});
    let store = Store::new(std::iter::once(update).chain(answers));
    let session = Session::new();
    after(&store.memory(), &session, question(), Vec::new());
    (store, session)
}

fn status(status: &str) -> Value {
    json!({"update_id": "update/1", "status": status})
}

#[test]
fn invoking_async_when_search_returns_memories_injects_memory_message_async() {
    let general = found("search-1", &["The user prefers concise answers."]);
    let store = Store::new([general, found("search-2", &["Speaks French."])]);
    let turn = before(&store.memory(), &Session::new(), question());
    let messages: Vec<_> = turn.context().iter().flat_map(|(_, it)| it).collect();
    let [message] = <[_; 1]>::try_from(messages).unwrap();
    assert_eq!(message.role, Role::USER);
    assert_eq!(
        message.text(),
        "## Memories\nConsider the following memories when answering user questions:\nThe user prefers concise answers.\n\
         Speaks French."
    );
    let requests = store.requests();
    let request = &requests[1];
    assert_eq!(request.method, Method::POST);
    assert_eq!(
        request.path,
        "memory_stores/test_store:search_memories?api-version=v1"
    );
    let item = json!({"type": "message", "role": "user", "content": "What do I prefer?"});
    assert_eq!(
        store.bodies("search_memories")[1],
        json!({"scope": "user_123", "items": [item]})
    );
}

#[test]
fn invoking_async_when_search_returns_no_usable_memories_returns_only_input_messages_async() {
    let store = Store::new([found("s1", &["", "   "]), json!({"memories": []})]);
    let turn = before(&store.memory(), &Session::new(), question());
    assert_eq!(added(&turn), Vec::<String>::new());
}

#[test]
fn invoking_async_redacts_scope_and_memory_text_in_search_logs_async() {
    let memory = "Prefers concise answers.";
    let answers = [found("s1", &[]), found("s2", &[memory])];
    for store in [Store::new(answers), Store::broken()] {
        let logs = Logs::start();
        let provider = store.memory();
        let turn = before(&provider, &Session::new(), question());
        after(&provider, &Session::new(), question(), Vec::new());
        let texts = logs.texts();
        assert_ne!(texts.len(), 0);
        for text in &texts {
            for secret in ["user_123", memory, "What do I prefer?"] {
                assert!(!text.contains(secret), "{text}");
            }
        }
        let shown = format!("{provider:?}");
        assert!(!shown.contains("user_123"), "{shown}");
        for text in added(&turn) {
            assert!(text.ends_with(memory), "{text}");
        }
    }
}

#[test]
fn when_updates_completed_async_without_pending_update_does_not_poll_async() {
    let store = Store::default();
    let session = Session::new();
    run(store.memory().wait_for_updates(&session, SOON)).unwrap();
    assert_eq!(store.requests().len(), 0);
}

#[test]
fn when_updates_completed_async_polls_until_successful_then_clears_pending_update_async() {
    for end in ["completed", "superseded"] {
        let answers = [status("queued"), status("in_progress"), status(end)];
        let (store, session) = pending(answers);
        let memory = store.memory();
        run(memory.wait_for_updates(&session, SOON)).unwrap();
        let requests = store.requests();
        assert_eq!(requests.len(), 4);
        for request in &requests[1..] {
            assert_eq!(request.method, Method::GET);
            assert_eq!(
                request.path,
                "memory_stores/test_store/updates/update%2F1?api-version=v1"
            );
        }
        run(memory.wait_for_updates(&session, SOON)).unwrap();
        assert_eq!(store.requests().len(), 4);
        // The next update still continues this one.
        assert_eq!(state(&session)["previous_update_id"], "update/1");
    }
}

#[test]
fn when_updates_completed_async_reports_failure_and_keeps_pending_update_async() {
    let mut failed = status("failed");
    failed["error"] = json!({"code": "quota", "message": "Memory extraction failed."});
    let (store, session) = pending([failed, status("no such status"), status("completed")]);
    let memory = store.memory();
    let wait = || run(memory.wait_for_updates(&session, SOON));
    let error = wait().unwrap_err();
    assert!(
        error.message().contains("Memory extraction failed."),
        "{error}"
    );
    assert!(wait().unwrap_err().message().contains("status"));
    wait().unwrap();
    assert_eq!(store.requests().len(), 4);
}

/// In Rust a caller stops by dropping the call.
#[test]
fn when_updates_completed_async_honors_cancellation_before_polling_async() {
    let (store, session) = pending([status("completed")]);
    let memory = store.memory();
    drop(memory.wait_for_updates(&session, SOON));
    assert_eq!(store.requests().len(), 1);
    // The update still waits, so a later call asks for it.
    run(memory.wait_for_updates(&session, SOON)).unwrap();
    assert_eq!(store.requests().len(), 2);
}
