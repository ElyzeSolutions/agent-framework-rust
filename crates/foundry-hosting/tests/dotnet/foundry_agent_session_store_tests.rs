//! `FoundryAgentSessionStoreTests.cs`: the sessions of agents in the state store of the service.

use std::sync::Arc;

use agent_framework_agent::{MemorySessionStore, SessionKey, SessionStore};
use agent_framework_core::Session;
use agent_framework_foundry_hosting::{
    FoundrySessions, MemoryStateStores, SessionStores, SharedSessions, session_key,
};
use agent_framework_testkit::Logs;

use crate::recorder::Recorder;
use crate::request::{context, scope};

/// The sessions of a request of this user, and the key of one of them.
fn sessions_of(all: &dyn SessionStores, user: &str) -> (Arc<dyn SessionStore>, SessionKey) {
    let request = context(Some("call"), Some(user), "sandbox-1");
    let scope = scope(&request);
    let key = session_key(Some(&scope), "shared-conversation").unwrap();
    (all.for_request(Some(&scope), &request), key)
}

fn in_memory() -> FoundrySessions {
    FoundrySessions::new(Arc::new(MemoryStateStores::new()))
}

fn owned_by(owner: &str) -> Session {
    let session = Session::new();
    session.set("owner", owner.to_owned());
    session
}

fn owner(session: Option<Session>) -> Option<String> {
    session?.get("owner").unwrap()
}

#[tokio::test]
async fn get_or_create_session_async_nothing_stored_returns_fresh_session_from_agent_async() {
    let stores = Recorder::default();
    let all = FoundrySessions::new(Arc::new(stores.clone()));
    let (store, key) = sessions_of(&all, "alice");
    let session = store.load_or_new(&key).await.unwrap();
    assert!(session.state().unwrap().is_empty());
    // A question changes nothing in the store.
    let log = stores.log();
    assert!(
        log.iter()
            .all(|line| line.starts_with("open ") || line.starts_with("get "))
    );
    assert!(store.load(&key).await.unwrap().is_none());
}

/// Bob knows the id of the conversation. The store of the service and a store of the program both keep the session of Alice away.
#[tokio::test]
async fn get_session_async_different_user_does_not_read_another_users_session_async() {
    let own_store = SharedSessions(Arc::new(MemorySessionStore::new()));
    let all: [&dyn SessionStores; 2] = [&in_memory(), &own_store];
    for all in all {
        let (alice, her_key) = sessions_of(all, "alice");
        alice.save(&her_key, &owned_by("alice")).await.unwrap();
        let (bob, his_key) = sessions_of(all, "bob");
        assert!(bob.load(&his_key).await.unwrap().is_none());
        let (alice, _) = sessions_of(all, "alice");
        let hers = alice.load(&her_key).await.unwrap();
        assert_eq!(owner(hers).unwrap(), "alice");
    }
}

/// Two agents of one server keep their sessions under two names.
#[tokio::test]
async fn get_session_async_different_agent_does_not_read_another_agents_session_async() {
    let stores = MemoryStateStores::new();
    let of_agent = |name: &str| {
        let all = FoundrySessions::new(Arc::new(stores.clone()));
        sessions_of(&all.with_name(name).unwrap(), "alice")
    };
    let (concierge, key) = of_agent("concierge_sessions");
    concierge.save(&key, &owned_by("concierge")).await.unwrap();
    let (researcher, key) = of_agent("researcher_sessions");
    assert!(researcher.load(&key).await.unwrap().is_none());
    let (concierge, key) = of_agent("concierge_sessions");
    let known = concierge.load(&key).await.unwrap();
    assert_eq!(owner(known).unwrap(), "concierge");
}

#[tokio::test]
async fn delete_session_async_removes_only_the_targeted_session_async() {
    let all = in_memory();
    for user in ["alice", "bob"] {
        let (store, key) = sessions_of(&all, user);
        store.save(&key, &owned_by(user)).await.unwrap();
    }
    let (alice, key) = sessions_of(&all, "alice");
    let other = SessionKey::new("other-conversation").unwrap();
    alice.save(&other, &owned_by("other")).await.unwrap();
    alice.delete(&key).await.unwrap();
    assert!(alice.load(&key).await.unwrap().is_none());
    assert_eq!(owner(alice.load(&other).await.unwrap()).unwrap(), "other");
    let (bob, key) = sessions_of(&all, "bob");
    assert_eq!(owner(bob.load(&key).await.unwrap()).unwrap(), "bob");
}

#[tokio::test]
async fn delete_session_async_nothing_stored_logs_the_ignored_not_found_at_debug_async() {
    let logs = Logs::start();
    let (store, key) = sessions_of(&in_memory(), "alice");
    store.delete(&key).await.unwrap();
    let lines = logs.lines();
    let [(level, text)] = lines.as_slice() else {
        panic!("one line, and not {lines:?}");
    };
    assert_eq!(*level, tracing::Level::DEBUG);
    assert!(text.contains("nothing is deleted"));
    // Neither the user nor the conversation is in the log.
    assert!(!text.contains("alice") && !text.contains("shared-conversation"));
}

#[tokio::test]
async fn delete_session_async_stored_session_does_not_log_async() {
    let (store, key) = sessions_of(&in_memory(), "alice");
    store.save(&key, &Session::new()).await.unwrap();
    let logs = Logs::start();
    store.delete(&key).await.unwrap();
    assert_eq!(logs.lines(), []);
}

/// The service keeps the state of a container that ran the Python version. So the names stay the same, also with letters of all kinds.
#[test]
fn build_item_key_unicode_identity_and_session_id_preserve_persisted_key_format() {
    let request = context(Some("call"), Some("café-\u{1F9EA}"), "sandbox-14");
    // `hashlib.sha256` of `["café-🧪","sandbox-14"]` in Python.
    assert_eq!(
        scope(&request).storage_key(),
        "19352ea3357853ee971b2b098087847393cf26c478f3915494facd7ee9b0e1c9"
    );
}
