//! Histories when something goes wrong.

use std::time::Duration;

use agent_framework_core::{HistoryStore, Session};
use agent_framework_redis::{RedisHistory, RedisHistoryBuilder};
use agent_framework_testkit::check_history_rule;
use agent_framework_types::{ErrorKind, Message};
use tokio::time::timeout;

use crate::support::Fake;
use crate::support::server::Trouble;
use crate::support::talk::{KEY, history, keeping, load, s1, save, seed, texts};

/// A history that does not wait long for an answer.
fn hasty(fake: &Fake) -> RedisHistoryBuilder {
    let connection = fake.connection().time_limit(Duration::from_millis(100));
    let builder = RedisHistory::builder(connection);
    builder.source_id("mem").application_id("test-app")
}

fn two() -> [Message; 2] {
    [Message::user("one"), Message::assistant("two")]
}

#[tokio::test]
async fn a_history_gives_back_what_it_takes() {
    let fake = Fake::new().await;
    check_history_rule(|| history(&fake), s1()).await;
}

/// The next try looks if the server has the messages. So each message is there one time.
#[tokio::test]
async fn a_lost_answer_does_not_double_the_messages() {
    for limit in [None, Some(3), Some(1)] {
        for command in ["WATCH", "LRANGE", "RPUSH", "EXEC"] {
            for trouble in [Trouble::BreakBefore, Trouble::BreakAfter, Trouble::Silence] {
                let fake = Fake::new().await;
                seed(&fake, &[Message::user("zero"), Message::assistant("0")]);
                fake.once(command, trouble.clone());
                let store =
                    limit.map_or_else(|| hasty(&fake), |limit| hasty(&fake).max_messages(limit));
                let store = store.build().unwrap();
                let saved = store.save(&s1(), &two()).await;
                let what = format!("{limit:?} {command} {trouble:?} {saved:?}");
                let stored = fake.list(KEY).len();
                if saved.is_err() {
                    // Before the transaction nothing is written, and the caller hears it.
                    assert_eq!(stored, 2, "{what}");
                    assert!(command != "EXEC", "{what}");
                    continue;
                }
                let expected = ["zero", "0", "one", "two"];
                let expected = &expected[4 - limit.unwrap_or(4)..];
                assert_eq!(texts(&load(&store).await), expected, "{what}");
            }
        }
    }
}

/// Each saver adds its own message, and nobody loses one.
#[tokio::test]
async fn savers_of_one_session_wait_for_each_other() {
    for limit in [None, Some(100)] {
        let fake = Fake::new().await;
        let store = || limit.map_or_else(|| history(&fake), |limit| keeping(&fake, limit));
        let savers = (0..4).map(|index| {
            let store = store();
            async move {
                for part in 0..5 {
                    save(&store, &[Message::user(format!("{index} {part}"))]).await;
                }
            }
        });
        futures_util::future::join_all(savers).await;
        let mut texts = texts(&load(&store()).await);
        texts.sort_unstable();
        texts.dedup();
        assert_eq!(texts.len(), 20);
    }
}

/// A caller that stops waiting must not leave a watch or an open transaction for the next one.
#[tokio::test]
async fn a_dropped_save_leaves_nothing_behind() {
    for command in ["WATCH", "LRANGE", "MULTI", "RPUSH", "EXEC"] {
        let fake = Fake::new().await;
        let store = history(&fake);
        save(&store, &[Message::user("first")]).await;
        fake.once(command, Trouble::Silence);
        let (session, messages) = (s1(), two());
        let dropped = store.save(&session, &messages);
        let dropped = timeout(Duration::from_millis(50), dropped).await;
        assert!(dropped.is_err(), "{command}");
        save(&store, &[Message::user("last")]).await;
        let stored = texts(&load(&store).await);
        let all_or_none = stored == ["first", "last"] || stored == ["first", "one", "two", "last"];
        assert!(all_or_none, "{command} {stored:?}");
    }
}

#[tokio::test]
async fn a_connection_that_the_server_closed_is_opened_again() {
    let fake = Fake::new().await;
    let store = history(&fake);
    save(&store, &[Message::user("one")]).await;
    assert_eq!(load(&store).await.len(), 1);
    for text in ["two", "three"] {
        fake.close_all();
        save(&store, &[Message::user(text)]).await;
        fake.close_all();
        load(&store).await;
    }
    assert_eq!(texts(&load(&store).await), ["one", "two", "three"]);
    assert_eq!(store.count(&s1()).await.unwrap(), 3);
}

/// The server refuses the write, for example because it has no memory left.
#[tokio::test]
async fn a_refused_write_is_an_error() {
    for command in ["RPUSH", "EXEC"] {
        let fake = Fake::new().await;
        fake.once(command, Trouble::Refuse("OOM command not allowed: hello"));
        let error = history(&fake).save(&s1(), &two()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert!(!error.message().contains("hello"), "{error}");
        assert_eq!(fake.list(KEY).len(), 0);
    }
}

#[tokio::test]
async fn a_very_long_message_and_a_long_list_are_no_problem() {
    let fake = Fake::new().await;
    let store = keeping(&fake, 5000);
    let long = "é\0\"\n".repeat(500_000);
    let mut messages = vec![Message::user(long.as_str())];
    messages.extend((0..5000).map(|index| Message::user(index.to_string())));
    let session = Session::with_id("a|b:c*\n");
    store.save(&session, &messages[..1]).await.unwrap();
    assert_eq!(store.load(&session).await.unwrap()[0].text(), long);
    store.save(&session, &messages).await.unwrap();
    let loaded = store.load(&session).await.unwrap();
    assert_eq!(loaded.len(), 5000);
    assert_eq!(loaded[0].text(), "0");
}
