//! One person or session never reads another one.

use agent_framework_core::types::{ErrorKind, Message};
use agent_framework_core::{HistoryStore, Session};
use agent_framework_cosmos::{CosmosHistory, CosmosHistoryBuilder, Environment, Owner};
use serde_json::json;

use crate::support::Fake;

/// Ids that try to be more than an id.
const STRANGE: [&str; 9] = [
    "s1",
    "S1",
    "s1 ",
    "../s1",
    "s1\"],[\"s2",
    "s1' OR 1=1 --",
    "c.session_id",
    "Zoë 🚀",
    "a\nb: c",
];

fn builder(fake: &Fake) -> CosmosHistoryBuilder {
    let builder = CosmosHistory::builder().client(fake.client());
    let builder = builder.environment(Environment::empty());
    builder.database("db1").container("history")
}

#[tokio::test]
async fn strange_session_ids_stay_apart() {
    let fake = Fake::new();
    let store = builder(&fake).build().unwrap();
    for id in STRANGE {
        store
            .save(&Session::with_id(id), &[Message::user(id)])
            .await
            .unwrap();
    }
    for id in STRANGE {
        let messages = store.load(&Session::with_id(id)).await.unwrap();
        assert_eq!(messages, [Message::user(id)]);
    }
    store.clear(&Session::with_id("s1")).await.unwrap();
    let mut left = STRANGE[1..].to_vec();
    left.sort_unstable();
    assert_eq!(store.sessions().await.unwrap(), left);
    // An id is never a part of an address or of the text of a query.
    for seen in fake.seen() {
        assert!(!seen.path.contains("s1"), "{}", seen.path);
        if seen.is_query() {
            assert!(!seen.query().contains("s1"));
        }
    }
}

#[tokio::test]
async fn two_stores_share_a_session_and_do_not_see_each_other() {
    let fake = Fake::new();
    let session = Session::with_id("s1");
    let (one, two) = (
        builder(&fake).source_id("one"),
        builder(&fake).source_id("two"),
    );
    let (one, two) = (one.build().unwrap(), two.build().unwrap());
    one.save(&session, &["for one".into()]).await.unwrap();
    two.save(&session, &["for two".into()]).await.unwrap();
    assert_eq!(
        one.load(&session).await.unwrap(),
        [Message::user("for one")]
    );
    one.clear(&session).await.unwrap();
    assert_eq!(
        two.load(&session).await.unwrap(),
        [Message::user("for two")]
    );
}

fn owner(user: &str) -> Owner {
    Owner {
        tenant_id: "t".into(),
        user_id: user.into(),
    }
}

#[tokio::test]
async fn a_guessed_session_id_of_another_person_finds_nothing() {
    let fake = Fake::new();
    let of = |user: &'static str| {
        builder(&fake)
            .owner(move |_| Ok(owner(user)))
            .build()
            .unwrap()
    };
    let (ann, bob) = (of("ann"), of("bob"));
    let session = Session::with_id("s1");
    ann.save(&session, &["secret".into()]).await.unwrap();

    assert_eq!(bob.load(&session).await.unwrap(), []);
    assert_eq!(bob.count(&session).await.unwrap(), 0);
    assert_eq!(bob.clear(&session).await.unwrap(), 0);
    assert_eq!(
        bob.sessions_of(&owner("bob")).await.unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(ann.sessions_of(&owner("ann")).await.unwrap(), ["s1"]);
    assert_eq!(ann.load(&session).await.unwrap(), [Message::user("secret")]);
    let document = &fake.documents("history")[0];
    assert_eq!(
        (&document["tenant_id"], &document["user_id"]),
        (&json!("t"), &json!("ann"))
    );
}

#[tokio::test]
async fn a_session_without_a_clear_owner_is_an_error() {
    let fake = Fake::new();
    let store = builder(&fake).owner(|_| Ok(owner(" "))).build().unwrap();
    let session = Session::with_id("s1");
    let error = store.load(&session).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    store.save(&session, &["a".into()]).await.unwrap_err();
    assert!(fake.seen().is_empty());
}

#[tokio::test]
async fn an_owner_in_a_container_of_another_form_is_an_error() {
    let fake = Fake::new();
    fake.history_table();
    let store = builder(&fake).owner(|_| Ok(owner("ann"))).build().unwrap();
    let error = store.load(&Session::with_id("s1")).await.unwrap_err();
    assert!(error.message().contains("another partition key"), "{error}");
}
