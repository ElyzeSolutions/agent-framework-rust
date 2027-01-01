//! Which version a save may replace.

use std::sync::Arc;

use agent_framework_agent::SessionStore;
use agent_framework_azure_storage::SessionChanged;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_core::{AgentStream, RunRequest, Session, StopToken};
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_testkit::{ActingAgent, HttpReply, in_time};
use agent_framework_transport::TransportErrorKind;
use http::Method;

use crate::support::{Service, Trouble, key, refused, session, text, write};

fn is_changed(error: &Error) -> bool {
    let source = std::error::Error::source(error);
    error.kind() == ErrorKind::Storage
        && source.is_some_and(<dyn std::error::Error>::is::<SessionChanged>)
}

fn one() -> agent_framework_agent::SessionKey {
    key("1", &[("agent", "a"), ("user", "u")])
}

async fn stored(service: &Service) -> Session {
    service.store().load(&one()).await.unwrap().unwrap()
}

#[tokio::test]
async fn two_processes_cannot_lose_the_work_of_each_other() {
    let service = Service::new();
    let (here, there) = (service.store(), service.store());
    here.save(&one(), &session("start")).await.unwrap();
    let own = here.load(&one()).await.unwrap().unwrap();
    let other = there.load(&one()).await.unwrap().unwrap();
    write(&other, "other");
    there.save(&one(), &other).await.unwrap();
    write(&own, "own");
    assert!(is_changed(&here.save(&one(), &own).await.unwrap_err()));
    assert_eq!(text(&stored(&service).await), "other");
    // The refusal is no accident of the first try.
    assert!(is_changed(&here.save(&one(), &own).await.unwrap_err()));

    let own = here.load(&one()).await.unwrap().unwrap();
    write(&own, "own");
    here.save(&one(), &own).await.unwrap();
    assert_eq!(text(&stored(&service).await), "own");
}

#[tokio::test]
async fn a_session_that_nobody_loaded_replaces_nothing() {
    let service = Service::new();
    let store = service.store();
    store.save(&one(), &session("first")).await.unwrap();
    let error = store.save(&one(), &session("second")).await.unwrap_err();
    assert!(is_changed(&error));
    assert_eq!(text(&stored(&service).await), "first");
}

#[tokio::test]
async fn a_removed_session_does_not_come_back() {
    let service = Service::new();
    let store = service.store();
    let old = session("old");
    store.save(&one(), &old).await.unwrap();
    service.store().delete(&one()).await.unwrap();
    assert!(is_changed(&store.save(&one(), &old).await.unwrap_err()));
    assert_eq!(service.names(), Vec::<String>::new());
    // Also not when the container is gone.
    service.state().containers.clear();
    assert!(is_changed(&store.save(&one(), &old).await.unwrap_err()));
    assert!(service.state().containers.is_empty());
}

#[tokio::test]
async fn the_version_of_one_key_does_not_count_for_another_one() {
    let service = Service::new();
    let store = service.store();
    let other = key("1", &[("agent", "a"), ("user", "somebody else")]);
    store.save(&other, &session("other")).await.unwrap();
    let own = session("own");
    store.save(&one(), &own).await.unwrap();
    assert!(is_changed(&store.save(&other, &own).await.unwrap_err()));
    let kept = store.load(&other).await.unwrap().unwrap();
    assert_eq!(text(&kept), "other");
    // A branch of a conversation is a new blob.
    let branch = key("2", &[("agent", "a"), ("user", "u")]);
    store.save(&branch, &own).await.unwrap();
    store.save(&one(), &own).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_write_without_an_answer_is_not_a_change_of_somebody_else() {
    let service = Service::new();
    let store = service.store();
    let own = session("first");
    // The service wrote it, but the answer was lost. The second try finds the own blob.
    let lost = || Trouble::After(HttpReply::Fail(TransportErrorKind::Interrupted));
    service.trouble(
        Method::PUT,
        Trouble::Before(refused(404, "ContainerNotFound")),
    );
    service.trouble(Method::PUT, lost());
    service.trouble(Method::PUT, lost());
    store.save(&one(), &own).await.unwrap();
    assert_eq!(text(&stored(&service).await), "first");
    // The same for a blob that is there.
    write(&own, "second");
    service.trouble(Method::PUT, lost());
    store.save(&one(), &own).await.unwrap();
    write(&own, "third");
    store.save(&one(), &own).await.unwrap();
    assert_eq!(text(&stored(&service).await), "third");
}

#[tokio::test]
async fn a_dropped_save_does_not_lock_the_session() {
    for is_new in [true, false] {
        let service = Service::new();
        let store = service.store();
        store
            .save(&key("0", &[("agent", "a")]), &session(""))
            .await
            .unwrap();
        let own = session("first");
        if !is_new {
            store.save(&one(), &own).await.unwrap();
        }
        write(&own, "dropped");
        let before = service.count("PUT");
        service.trouble(Method::PUT, Trouble::After(HttpReply::Silent));
        let work = {
            let (store, own) = (store.clone(), own.clone());
            tokio::spawn(async move { store.save(&one(), &own).await })
        };
        while service.count("PUT") == before {
            tokio::task::yield_now().await;
        }
        work.abort();
        assert!(work.await.unwrap_err().is_cancelled());
        assert_eq!(text(&stored(&service).await), "dropped");

        write(&own, "last");
        in_time(store.save(&one(), &own)).await.unwrap();
        assert_eq!(text(&stored(&service).await), "last");
        // Somebody else wrote after a dropped save: this one still counts.
        let other = stored(&service).await;
        write(&other, "other");
        service.store().save(&one(), &other).await.unwrap();
        assert!(is_changed(&store.save(&one(), &own).await.unwrap_err()));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn saves_of_one_session_at_the_same_time_all_succeed() {
    let service = Service::new();
    let store = service.store();
    let own = session("start");
    let work: Vec<_> = (0..16)
        .map(|_| {
            let (store, own) = (store.clone(), own.clone());
            tokio::spawn(async move { store.save(&one(), &own).await })
        })
        .collect();
    for save in work {
        save.await.unwrap().unwrap();
    }
    assert_eq!(text(&stored(&service).await), "start");
}

/// A person asks for a new conversation, for example with a command of Telegram. The store refuses a session that nobody loaded.
#[tokio::test]
async fn a_new_conversation_takes_the_place_of_the_old_one() {
    let service = Service::new();
    let state = AgentState::new(ActingAgent::saying("ok")).sessions(Arc::new(service.store()));
    let key = state.key(&Owner::new("ana").unwrap(), "chat").unwrap();
    let stop = StopToken::new();
    // Without an old one, with an old one, and one more time.
    for _ in 0..3 {
        in_time(state.start_again(&key, &stop)).await.unwrap();
        let old = state.open(&key, &stop).await.unwrap();
        assert!(!old.session().contains("runs"));
        assert_ne!(old.session().id(), key.session_id());
        let agent = state.agent().await.unwrap();
        let run = old.run(&*agent, RunRequest::new("hi"), &stop, AgentStream::finish);
        in_time(run).await.unwrap();
    }
    assert_eq!(service.names().len(), 1);
}

/// The first delete did its work, but its answer was lost. The next one must not take what came after it.
#[tokio::test(start_paused = true)]
async fn a_repeated_delete_does_not_remove_a_new_session() {
    let service = Service::new();
    let (here, there) = (service.store(), service.store());
    here.save(&one(), &session("old")).await.unwrap();
    let lost = HttpReply::Fail(TransportErrorKind::Interrupted);
    service.trouble(Method::DELETE, Trouble::After(lost));
    let replace = async {
        while service.count("DELETE") == 0 {
            tokio::task::yield_now().await;
        }
        assert!(there.load(&one()).await.unwrap().is_none());
        there.save(&one(), &session("new")).await.unwrap();
    };
    let key = one();
    let (end, ()) = tokio::join!(here.delete(&key), replace);
    assert!(is_changed(&end.unwrap_err()));
    assert_eq!(text(&stored(&service).await), "new");

    // Without a new session, the lost answer is no problem.
    let lost = HttpReply::Fail(TransportErrorKind::Interrupted);
    service.trouble(Method::DELETE, Trouble::After(lost));
    here.delete(&key).await.unwrap();
    assert_eq!(service.names(), Vec::<String>::new());
}

#[tokio::test]
async fn a_session_that_nobody_could_read_replaces_nothing() {
    let nested = |depth: usize| {
        (0..depth).fold(serde_json::json!(0), |inside, _| {
            serde_json::json!([inside])
        })
    };
    let service = Service::new();
    let store = service.store();
    let own = session("good");
    // The session and its state are two more.
    own.set("deep", nested(125));
    store.save(&one(), &own).await.unwrap();
    assert_eq!(text(&stored(&service).await), "good");
    own.set("deep", nested(126));
    let error = store.save(&one(), &own).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    assert_eq!(text(&stored(&service).await), "good");
}
