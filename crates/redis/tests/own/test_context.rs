//! Memories when something goes wrong, and with a real server.

use std::time::Duration;

use agent_framework_core::embedding::Element;
use agent_framework_redis::redis::{Client, cmd};
use agent_framework_redis::{RedisConnection, RedisContext, RedisContextBuilder, RedisSettings};
use agent_framework_types::{ErrorKind, Message};
use uuid::Uuid;

use crate::records::Embedder;
use crate::support::Fake;
use crate::support::memory::{ask, finish, memory, remember};
use crate::support::server::Trouble;

/// Somebody deletes the index while the program runs. The next run makes it again, and it finds the old memories.
#[tokio::test]
async fn a_deleted_index_comes_back() {
    let fake = Fake::new().await;
    let provider = memory(&fake).build().unwrap();
    remember(&provider, &["green tea"]).await;
    fake.run(&["FT.DROPINDEX", "context"]);
    let error = ask(&provider, "tea").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let found = ask(&provider, "tea").await.unwrap();
    assert!(found[0].text().ends_with("green tea"), "{found:?}");
}

/// A run has all its memories or none, and each one time.
#[tokio::test]
async fn a_run_is_remembered_as_a_whole() {
    for (trouble, count) in [
        (Trouble::BreakBefore, 2),
        (Trouble::BreakAfter, 2),
        (Trouble::Refuse("OOM no memory"), 0),
    ] {
        let fake = Fake::new().await;
        let provider = memory(&fake).build().unwrap();
        ask(&provider, "hello").await.unwrap();
        fake.once("EXEC", trouble.clone());
        let input = vec![Message::user("one")];
        let done = finish(&provider, input, vec![Message::assistant("two")]).await;
        assert_eq!(done.is_ok(), count > 0, "{trouble:?}");
        assert_eq!(fake.keys().len(), count, "{trouble:?}");
    }
}

#[tokio::test]
async fn runs_that_start_together_make_one_index() {
    let fake = Fake::new().await;
    let provider = memory(&fake).build().unwrap();
    let runs = (0..10).map(|_| ask(&provider, "hello"));
    for run in futures_util::future::join_all(runs).await {
        assert_eq!(run.unwrap(), []);
    }
    assert_eq!(fake.commands("FT.CREATE").len(), 1);
}

/// A run that nobody waits for any more must not stop the others. This connection says nothing any more, so the next run hears a
/// timeout, and the one after it has a new connection.
#[tokio::test]
async fn a_dropped_run_does_not_hold_the_others() {
    let fake = Fake::new().await;
    let connection = fake.connection().time_limit(Duration::from_millis(200));
    let provider = RedisContext::builder(connection)
        .id("ctx")
        .user_id("user-1");
    let provider = provider.build().unwrap();
    fake.once("FT.CREATE", Trouble::Silence);
    let limit = Duration::from_millis(50);
    let dropped = tokio::time::timeout(limit, ask(&provider, "hello")).await;
    assert!(dropped.is_err());
    let error = ask(&provider, "hello").await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    assert_eq!(ask(&provider, "hello").await.unwrap(), []);
}

/// A question with a whole book in it still has a short query.
#[tokio::test]
async fn a_very_long_question_uses_its_first_words() {
    let fake = Fake::new().await;
    let provider = memory(&fake).build().unwrap();
    let book: Vec<_> = (0..100_000).map(|index| format!("w{index}")).collect();
    ask(&provider, &book.join(" ")).await.unwrap();
    let search = fake.commands("FT.SEARCH").remove(0);
    assert!(search.len() < 2100, "{}", search.len());
}

/// The same talk with each server: two people, a question with words, and a question with a meaning.
async fn talk(builder: impl Fn(&str) -> RedisContextBuilder) {
    let (ann, bob) = (
        builder("ann").build().unwrap(),
        builder("bob").build().unwrap(),
    );
    remember(&ann, &["I drink green-tea, e.g. sencha.", "My car is red."]).await;
    remember(&bob, &["Bob likes tea with milk."]).await;
    for (question, expected) in [
        ("Which tea?", Some("sencha")),
        ("SENCHA*|@content:{x}", Some("sencha")),
        ("milk", None),
        ("-- () ~", None),
    ] {
        let found = ask(&ann, question).await.unwrap();
        let text = found.first().map(Message::text);
        assert_eq!(text.is_some(), expected.is_some(), "{question} {text:?}");
        if let (Some(text), Some(word)) = (text, expected) {
            assert!(text.contains(word) && !text.contains("milk"), "{text}");
        }
    }
    let embedder = Embedder::new([1.0, 0.0]);
    let near = builder("ann").embedder("embedding", 2, embedder);
    let near = near.index_name(format!("near-{}", Uuid::new_v4()));
    let near = near
        .key_prefix(format!("near-{}", Uuid::new_v4()))
        .build()
        .unwrap();
    remember(&near, &["green tea", "red car"]).await;
    let found = ask(&near, "a car").await.unwrap().remove(0).text();
    let (car, tea) = (
        found.find("red car").unwrap(),
        found.find("green tea").unwrap(),
    );
    // Both have the same meaning here, so the words decide.
    assert!(car < tea, "{found}");
    assert_eq!(ann.all().await.unwrap().len(), 2);
}

#[tokio::test]
async fn memories_are_found_by_words_and_meaning() {
    let fake = Fake::new().await;
    talk(|user| memory(&fake).user_id(user)).await;
}

#[tokio::test]
#[ignore = "needs a Redis server with Search and JSON in REDIS_VECTOR_TEST_URL"]
async fn a_real_server_finds_memories() {
    let url = std::env::var("REDIS_VECTOR_TEST_URL").unwrap();
    let connection = RedisConnection::new(&RedisSettings::new().url(url.as_str())).unwrap();
    let name = format!("af-test-{}", Uuid::new_v4());
    talk(|user| {
        let builder = RedisContext::builder(connection.clone())
            .id("ctx")
            .user_id(user);
        builder.index_name(&name).key_prefix(&name)
    })
    .await;
    let client = Client::open(url).unwrap();
    let mut raw = client.get_multiplexed_async_connection().await.unwrap();
    let indexes: Vec<String> = cmd("FT._LIST").query_async(&mut raw).await.unwrap();
    for index in indexes {
        if index == name || index.starts_with("near-") {
            let mut delete = cmd("FT.DROPINDEX");
            let _: () = delete
                .arg(index)
                .arg("DD")
                .query_async(&mut raw)
                .await
                .unwrap();
        }
    }
}

/// A 32 bit float can hold these numbers, and the smaller types of the server cannot.
#[tokio::test]
async fn a_number_that_the_index_cannot_hold_is_refused() {
    let brain = || Element::Other("bfloat16".to_owned());
    for (element, number) in [(Element::Float16, 70_000.0), (brain(), f32::MAX)] {
        let fake = Fake::new().await;
        let provider = memory(&fake).element(element);
        let provider = provider.embedder("embedding", 2, Embedder::new([number, 0.0]));
        let provider = provider.build().unwrap();
        let input = vec![Message::user("I prefer tea")];
        let error = finish(&provider, input, Vec::new()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert_eq!(fake.commands("HSET").len(), 0);
    }
}

/// The index finds a memory only when its key starts with the prefix of the index.
#[tokio::test]
async fn each_prefix_finds_its_memories() {
    for (prefix, start) in [
        ("notes", "notes:"),
        ("notes:", "notes:"),
        ("notes::", "notes::"),
        (":notes", ":notes:"),
    ] {
        let fake = Fake::new().await;
        let provider = memory(&fake).key_prefix(prefix).build().unwrap();
        remember(&provider, &["green tea"]).await;
        let key = fake.keys().remove(0);
        let id = key.strip_prefix(start).unwrap();
        assert!(Uuid::parse_str(id).is_ok(), "{key}");
        assert_eq!(provider.all().await.unwrap().len(), 1, "{prefix}");
    }
}
