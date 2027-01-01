//! Histories when something goes wrong.

use std::time::Duration;

use agent_framework_core::{HistoryStore, Session};
use agent_framework_redis::{RedisHistory, RedisHistoryBuilder};
use agent_framework_testkit::check_history_rule;
use agent_framework_types::{ErrorKind, Message};
use tokio::time::timeout;

use crate::support::Fake;
use crate::support::server::{Trouble, words};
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

/// The server has the messages, but its answer got lost. Then somebody else saves, and the limit moves them to another place.
#[tokio::test]
async fn a_lost_answer_and_another_saver_never_double_the_messages() {
    let fake = Fake::new().await;
    seed(&fake, &["X", "Y", "Z"].map(Message::user));
    let (mut is_sent, mut is_lost) = (false, false);
    let row = |text: &str| serde_json::to_string(&Message::user(text)).unwrap();
    let other = [
        vec!["RPUSH", KEY, &row("B")],
        vec!["LTRIM", KEY, "-3", "-1"],
    ]
    .map(|one| words(&one));
    fake.plan(move |command| {
        if command[0] == b"EXEC" && !is_sent {
            is_sent = true;
            return Trouble::BreakAfter;
        }
        if command[0] == b"WATCH" && is_sent && !is_lost {
            is_lost = true;
            return Trouble::After(other.to_vec());
        }
        Trouble::None
    });
    let saved = keeping(&fake, 3).save(&s1(), &[Message::user("A")]).await;
    assert_eq!(texts(&load(&history(&fake)).await), ["Z", "A", "B"]);
    // Nobody can see in the list if it worked.
    let error = saved.unwrap_err();
    assert!(error.message().contains("not known"), "{error}");
}

/// The server did not get the messages, and somebody else added one. The next try sees that, and saves them.
#[tokio::test]
async fn a_lost_request_and_another_saver_lose_nothing() {
    for limit in [None, Some(5)] {
        let fake = Fake::new().await;
        seed(&fake, &["X", "Y", "Z"].map(Message::user));
        let row = serde_json::to_string(&Message::user("B")).unwrap();
        let other = words(&["RPUSH", KEY, &row]);
        let (mut is_sent, mut is_lost) = (false, false);
        fake.plan(move |command| {
            if command[0] == b"EXEC" && !is_sent {
                is_sent = true;
                return Trouble::BreakBefore;
            }
            if command[0] == b"WATCH" && is_sent && !is_lost {
                is_lost = true;
                return Trouble::After(vec![other.clone()]);
            }
            Trouble::None
        });
        let store = limit.map_or_else(|| history(&fake), |limit| keeping(&fake, limit));
        save(&store, &[Message::user("A")]).await;
        assert_eq!(texts(&load(&store).await), ["X", "Y", "Z", "B", "A"]);
    }
}

/// The server cleared the list, but its answer got lost. What somebody saves after it must stay.
#[tokio::test]
async fn a_lost_answer_of_a_clear_does_not_clear_again() {
    for has_new in [false, true] {
        let fake = Fake::new().await;
        let store = history(&fake);
        save(&store, &[Message::user("old")]).await;
        load(&store).await;
        let row = serde_json::to_string(&Message::user("new")).unwrap();
        let (mut is_cleared, mut is_late) = (false, !has_new);
        fake.plan(move |command| {
            if command[0] == b"DEL" && !is_cleared {
                is_cleared = true;
                return Trouble::BreakAfter;
            }
            if is_cleared && !is_late && command[0] != b"CLIENT" {
                is_late = true;
                return Trouble::After(vec![words(&["RPUSH", KEY, &row])]);
            }
            Trouble::None
        });
        let cleared = store.clear(&s1()).await;
        // With new messages in the list, nobody can say if the clear worked.
        assert_eq!(cleared.is_err(), has_new, "{cleared:?}");
        assert_eq!(fake.list(KEY).len(), usize::from(has_new));
        assert_eq!(fake.commands("DEL").len(), 1);
    }
}

/// A connection that the server closed in the meantime does not make a clear fail.
#[tokio::test]
async fn a_clear_works_after_a_long_pause() {
    let fake = Fake::new().await;
    let store = history(&fake);
    save(&store, &[Message::user("old")]).await;
    load(&store).await;
    fake.close_all();
    store.clear(&s1()).await.unwrap();
    assert_eq!(fake.list(KEY).len(), 0);
}
