//! Sessions of several people, and unusual files.

use std::fs;

use agent_framework_agent::files::safe_name;
use agent_framework_agent::{
    FileSessionStore, MemorySessionStore, Providers, SessionHistory, SessionKey, SessionStore,
};
use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{HistoryStore, Session};
use agent_framework_testkit::Recorder;
use serde_json::{Value, json};
use tempfile::tempdir;

fn key(id: &str, owners: &[(&str, &str)]) -> SessionKey {
    let key = SessionKey::new(id).unwrap();
    let add = |key: SessionKey, (name, value): &(&str, &str)| key.with(*name, *value).unwrap();
    owners.iter().fold(key, add)
}

/// Keys that a careless name of a file would mix up.
fn keys() -> Vec<SessionKey> {
    vec![
        key("chat", &[]),
        key("chat", &[("user", "ana")]),
        key("chat", &[("user", "ben")]),
        key("chat", &[("user", "Ana")]),
        key("chat", &[("agent", "ana")]),
        key("chat", &[("agent", "x"), ("user", "ana")]),
        key("chat", &[("agent", "x,user=ana")]),
        key("ana/chat", &[]),
        key("chat/ana", &[]),
        key("[\"chat\",{\"user\":\"ana\"}]", &[]),
        key(&"x".repeat(128), &[("user", "ana")]),
        key(&"x".repeat(128), &[("user", "ben")]),
    ]
}

async fn check_keys(store: &dyn SessionStore) {
    let keys = keys();
    for (number, key) in keys.iter().enumerate() {
        assert!(store.load(key).await.unwrap().is_none(), "{key:?}");
        let session = Session::with_id(format!("session {number}"));
        store.save(key, &session).await.unwrap();
    }
    for (number, key) in keys.iter().enumerate() {
        let session = store.load(key).await.unwrap().unwrap();
        assert_eq!(session.id(), format!("session {number}"));
    }
    store.delete(&keys[1]).await.unwrap();
    assert!(store.load(&keys[1]).await.unwrap().is_none());
    assert!(store.load(&keys[2]).await.unwrap().is_some());

    // The order of the owners does not count.
    let other = key("chat", &[("user", "ana"), ("agent", "x")]);
    assert_eq!(store.load(&other).await.unwrap().unwrap().id(), "session 5");
}

#[tokio::test]
async fn a_store_keeps_people_apart() {
    check_keys(&MemorySessionStore::new()).await;
    let folder = tempdir().unwrap();
    check_keys(&FileSessionStore::new(&folder).unwrap()).await;
}

#[test]
fn a_blank_owner_is_an_error() {
    for (name, value) in [("user", ""), ("user", " \t"), ("", "ana"), (" ", "ana")] {
        let error = SessionKey::new("chat").unwrap().with(name, value);
        assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
    }
}

#[tokio::test]
async fn people_with_the_same_key_id_get_sessions_with_their_own_ids() {
    let store = MemorySessionStore::new();
    let [ana, ben] = ["ana", "ben"].map(|user| key("chat", &[("user", user)]));
    let session = store.load_or_new(&ana).await.unwrap();
    assert_ne!(session.id(), "chat");
    assert_ne!(session.id(), store.load_or_new(&ben).await.unwrap().id());
    store.save(&ana, &session).await.unwrap();
    let again = store.load_or_new(&ana).await.unwrap();
    assert_eq!(again.id(), session.id());
}

#[tokio::test]
async fn a_history_in_the_session_is_saved_with_it() {
    let folder = tempdir().unwrap();
    let store = FileSessionStore::new(&folder).unwrap();
    let key = key("chat", &[]);
    let session = store.load_or_new(&key).await.unwrap();
    let history = SessionHistory::new();
    let message = [Message::user("hello")];
    history.save(&session, &message).await.unwrap();
    store.save(&key, &session).await.unwrap();
    let again = store.load_or_new(&key).await.unwrap();
    assert_eq!(history.load(&again).await.unwrap(), message);
}

/// The store refuses to read such an id, so a save of it would end the conversation.
#[tokio::test]
async fn a_service_id_that_nobody_can_read_again_is_not_saved() {
    let folder = tempdir().unwrap();
    let store = FileSessionStore::new(&folder).unwrap();
    let key = key("chat", &[]);
    let session = Session::with_id("s");
    for good in [json!("conv"), json!({"conversation": "conv"})] {
        session.set_service_id(Some(good.clone()));
        store.save(&key, &session).await.unwrap();
        for bad in [json!(5), json!(true), json!(["conv"])] {
            session.set_service_id(Some(bad));
            let error = store.save(&key, &session).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            let loaded = store.load(&key).await.unwrap().unwrap();
            assert_eq!(loaded.service_id(), Some(good.clone()));
        }
    }
}

/// Writes a file for the key "chat", and loads it. Gives the text of the error, and whether the file is still there.
async fn load_file(text: &str) -> (Result<Session, String>, bool) {
    let folder = tempdir().unwrap();
    let store = FileSessionStore::new(&folder).unwrap();
    let key = key("chat", &[]);
    let path = store.path_of(&key).unwrap();
    fs::write(&path, text).unwrap();
    let loaded = store.load(&key).await;
    let loaded = loaded.map(Option::unwrap).map_err(|error| {
        assert_eq!(error.kind(), ErrorKind::Storage);
        error.to_string()
    });
    (loaded, path.exists())
}

#[tokio::test]
async fn good_json_that_this_version_cannot_read_is_not_moved_away() {
    let file = |state: &str| {
        format!(
            r#"{{"type":"session","session_id":"s","service_session_id":null,"state":{{"x":{state}}}}}"#
        )
    };
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    for state in [deep.as_str(), "1e999"] {
        let (loaded, is_there) = load_file(&file(state)).await;
        let error = loaded.unwrap_err();
        assert!(error.contains("Failed to restore session state"), "{error}");
        assert!(is_there);
    }
    // A file without a version is one of the first version.
    assert_eq!(load_file(&file("1")).await.0.unwrap().id(), "s");
}

#[tokio::test]
async fn a_file_with_another_form_is_an_error_and_stays() {
    let good = json!({"type": "session", "session_id": "s", "service_session_id": null, "state": {}, "version": "1.0"});
    assert!(load_file(&good.to_string()).await.0.is_ok());
    let wrong = [
        ("type", json!("chat")),
        ("session_id", json!(null)),
        ("service_session_id", json!(1)),
        ("state", json!([])),
        ("version", json!(1)),
        ("version", json!("2.0")),
    ];
    for (name, value) in wrong {
        let mut file = good.clone();
        file[name] = value;
        let (loaded, is_there) = load_file(&file.to_string()).await;
        loaded.unwrap_err();
        assert!(is_there, "{name}");
    }
    for name in ["type", "session_id", "service_session_id", "state"] {
        let mut file = good.clone();
        file.as_object_mut().unwrap().remove(name);
        let (loaded, is_there) = load_file(&file.to_string()).await;
        loaded.unwrap_err();
        assert!(is_there, "{name}");
    }
    for no_object in [Value::Null, json!([]), json!("text")] {
        let (loaded, is_there) = load_file(&no_object.to_string()).await;
        loaded.unwrap_err();
        assert!(is_there);
    }
}

#[test]
fn the_parts_can_go_to_other_threads() {
    fn check<T: Send + Sync>() {}
    check::<Providers>();
    check::<Box<dyn SessionStore>>();
    check::<FileSessionStore>();
}

/// The name of the file has the owner in Base32, and each reader of the log can read that.
#[tokio::test]
async fn the_line_about_a_corrupt_file_does_not_tell_its_owner() {
    let folder = tempdir().unwrap();
    let store = FileSessionStore::new(folder.path()).unwrap();
    let key = key("chat", &[("user", "ana@example.com")]);
    fs::write(store.path_of(&key).unwrap(), "{not-json").unwrap();
    let log = Recorder::start();
    store.load(&key).await.unwrap_err();
    let lines = log.everything();
    assert!(lines.contains("was corrupt"), "{lines}");
    let code = safe_name(r#"["chat",{"user":"ana@example.com"}]"#, "~owned-");
    assert!(!lines.contains(&code), "{lines}");
}
