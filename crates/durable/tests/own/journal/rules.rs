//! Who has the right to do a turn.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Clock, Session};
use agent_framework_durable::journal::{
    Claim, JournalNote, JournalStore, Lost, MemoryJournal, SavedNote, TurnKey,
};
use agent_framework_testkit::in_time;
use serde_json::json;

use super::{journal, key, ours, stores, wait};

#[tokio::test]
async fn a_second_worker_waits_and_then_goes_on() {
    let (_folder, stores) = stores();
    for store in stores {
        let (journal, clock) = journal(store);
        let first = ours(journal.claim(&key()).await.unwrap());
        assert!(first.left().await.unwrap().is_none());
        let session = Session::with_id("s1");
        session.set("progress", json!(1));
        first.save(&session).await.unwrap();
        let end = clock.wall() + Duration::from_mins(1);
        let Claim::Busy(until) = journal.claim(&key()).await.unwrap() else {
            panic!("the first worker is alive");
        };
        assert!(until <= end && until > end - Duration::from_millis(2));
        // The first worker says again and again that it is alive.
        clock.advance(Duration::from_secs(40));
        assert!(first.renew().await.unwrap());
        clock.advance(Duration::from_secs(40));
        let claim = journal.claim(&key()).await.unwrap();
        assert!(matches!(claim, Claim::Busy(_)));

        wait(&clock);
        let second = ours(journal.claim(&key()).await.unwrap());
        let left = second.left().await.unwrap().unwrap();
        assert!(!left.has_input);
        let left = left.session;
        assert_eq!(left.id(), "s1");
        assert_eq!(left.get("progress").unwrap(), Some(json!(1)));
        // The first one was only slow. It must not start anything any more.
        session.set("progress", json!(2));
        for _ in 0..2 {
            let error = first.save(&session).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Cancelled);
        }
        first.finish(json!("late")).await.unwrap_err();
        assert!(!first.renew().await.unwrap());
        second.finish(json!({"text": "done"})).await.unwrap();
        let Claim::Finished(answer) = journal.claim(&key()).await.unwrap() else {
            panic!("the turn is finished");
        };
        assert_eq!(answer, json!({"text": "done"}));
    }
}

#[tokio::test]
async fn a_turn_that_was_given_back_goes_on_at_once_and_is_no_failed_try() {
    let (_folder, stores) = stores();
    for store in stores {
        let (mut journal, _clock) = journal(store);
        journal.attempts = 2;
        for step in 0..5 {
            let turn = ours(journal.claim(&key()).await.unwrap());
            let left = turn.left().await.unwrap().map(|left| left.session);
            assert_eq!(left.is_some(), step > 0);
            let session = left.unwrap_or_default();
            session.set("step", json!(step));
            turn.save(&session).await.unwrap();
            turn.give_back().await.unwrap();
            turn.save(&Session::new()).await.unwrap_err();
        }
    }
}

/// A turn that ends the process each time must not do it for ever.
#[tokio::test]
async fn a_turn_starts_only_so_many_times() {
    let (_folder, stores) = stores();
    for store in stores {
        let (mut journal, clock) = journal(store);
        journal.attempts = 3;
        for _ in 0..3 {
            ours(journal.claim(&key()).await.unwrap());
            wait(&clock);
        }
        let claim = journal.claim(&key()).await.unwrap();
        assert!(matches!(claim, Claim::Lost(Lost::Attempts)), "{claim:?}");
    }
}

#[tokio::test]
async fn notes_of_another_version_do_not_start_the_turn_again() {
    let (_folder, stores) = stores();
    let texts = [
        r#"{"version":2,"attempt":1,"owner":"","until":0}"#,
        r#"{"new":"form"}"#,
        "",
        "{",
    ];
    for store in stores {
        let (journal, clock) = journal(Arc::clone(&store));
        for (number, text) in texts.into_iter().enumerate() {
            let key = TurnKey::new("s", number.to_string());
            let note = JournalNote::new(text, clock.wall() + Duration::from_mins(5));
            store.write(&key, None, note).await.unwrap().unwrap();
            let claim = journal.claim(&key).await.unwrap();
            assert!(matches!(claim, Claim::Lost(Lost::Version)), "{text}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_one_of_many_workers_gets_the_turn() {
    let (_folder, stores) = stores();
    for store in stores {
        let (journal, clock) = journal(store);
        // The first round makes the note, the next ones take it over.
        for round in 0..3 {
            let workers = (0..16).map(|_| {
                let journal = journal.clone();
                tokio::spawn(async move { journal.claim(&key()).await.unwrap() })
            });
            let workers: Vec<_> = workers.collect();
            let mut winners = 0;
            for worker in workers {
                let claim = in_time(worker).await.unwrap();
                winners += u32::from(matches!(claim, Claim::Ours(_)));
            }
            assert_eq!(winners, 1, "round {round}");
            wait(&clock);
        }
    }
}

#[tokio::test]
async fn notes_go_away_with_the_turn_the_session_and_the_time() {
    let (_folder, stores) = stores();
    for store in stores {
        let (journal, clock) = journal(Arc::clone(&store));
        let keys = [("a", "1"), ("a", "2"), ("b", "1"), ("../a", "/")];
        let keys = keys.map(|(session, turn)| TurnKey::new(session, turn));
        for key in &keys {
            ours(journal.claim(key).await.unwrap());
        }
        let left = async || {
            let mut left = Vec::new();
            for (number, key) in keys.iter().enumerate() {
                if store.read(key).await.unwrap().is_some() {
                    left.push(number);
                }
            }
            left
        };
        journal.purge().await.unwrap();
        assert_eq!(left().await, [0, 1, 2, 3]);
        for _ in 0..2 {
            journal.forget(&keys[0]).await.unwrap();
        }
        assert_eq!(left().await, [1, 2, 3]);
        for _ in 0..2 {
            journal.forget_session("a").await.unwrap();
        }
        assert_eq!(left().await, [2, 3]);
        clock.advance(Duration::from_hours(12));
        ours(journal.claim(&keys[2]).await.unwrap());
        clock.advance(Duration::from_hours(13));
        journal.purge().await.unwrap();
        assert_eq!(left().await, [2]);
    }
}

/// A worker that comes back after its turn was removed and started again must not write into the new one.
#[tokio::test]
async fn an_old_worker_cannot_write_into_a_new_turn_with_the_same_id() {
    let (_folder, stores) = stores();
    for store in stores {
        let (journal, _clock) = journal(store);
        let old = ours(journal.claim(&key()).await.unwrap());
        journal.forget(&key()).await.unwrap();
        old.save(&Session::new()).await.unwrap_err();
        let old = ours(journal.claim(&key()).await.unwrap());
        journal.forget_session(&key().session).await.unwrap();
        let new = ours(journal.claim(&key()).await.unwrap());
        old.finish(json!("old")).await.unwrap_err();
        new.finish(json!("new")).await.unwrap();
    }
}

/// A store on a network: the write arrives, and its answer does not.
struct Unsure {
    inner: MemoryJournal,
    loses_answer: AtomicBool,
}

impl JournalStore for Unsure {
    fn read<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<Option<SavedNote>>> {
        self.inner.read(key)
    }

    fn write<'a>(
        &'a self,
        key: &'a TurnKey,
        expected: Option<&'a str>,
        note: JournalNote,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        Box::pin(async move {
            let written = self.inner.write(key, expected, note).await;
            if self.loses_answer.swap(false, Ordering::SeqCst) {
                return Err(Error::new(ErrorKind::Storage, "the network is slow"));
            }
            written
        })
    }

    fn remove<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        self.inner.remove(key)
    }

    fn remove_session<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<()>> {
        self.inner.remove_session(session)
    }

    fn purge(&self, now: SystemTime) -> BoxFuture<'_, Result<()>> {
        self.inner.purge(now)
    }
}

#[tokio::test]
async fn a_write_whose_answer_got_lost_does_not_take_the_turn_away() {
    let store = Arc::new(Unsure {
        inner: MemoryJournal::new(),
        loses_answer: AtomicBool::new(false),
    });
    let (journal, _clock) = journal(Arc::<Unsure>::clone(&store));
    let turn = ours(journal.claim(&key()).await.unwrap());
    store.loses_answer.store(true, Ordering::SeqCst);
    let session = Session::new();
    let error = turn.save(&session).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    turn.save(&session).await.unwrap();
    store.loses_answer.store(true, Ordering::SeqCst);
    turn.finish(json!(1)).await.unwrap_err();
    turn.finish(json!(1)).await.unwrap();
    let claim = journal.claim(&key()).await.unwrap();
    assert!(matches!(claim, Claim::Finished(answer) if answer == json!(1)));
}

#[tokio::test]
async fn the_right_is_renewed_until_somebody_takes_it() {
    let (journal, clock) = journal(Arc::new(MemoryJournal::new()));
    let mut fast = journal.clone();
    fast.lease = Duration::from_millis(40);
    let turn = ours(fast.claim(&key()).await.unwrap());
    let before = clock.wall();
    clock.advance(Duration::from_millis(30));
    tokio::select! {
        error = turn.keep_alive() => panic!("{error}"),
        () = tokio::time::sleep(Duration::from_millis(60)) => {}
    }
    let Claim::Busy(until) = journal.claim(&key()).await.unwrap() else {
        panic!("the worker is alive");
    };
    assert!(until > before + Duration::from_millis(60));
    wait(&clock);
    ours(journal.claim(&key()).await.unwrap());
    let error = in_time(turn.keep_alive()).await;
    assert_eq!(error.kind(), ErrorKind::Cancelled);
}

#[tokio::test]
async fn debug_shows_no_text_of_the_conversation() {
    let secret = "SECRET-TEXT";
    let store = Arc::new(MemoryJournal::new());
    let (journal, _clock) = journal(Arc::<MemoryJournal>::clone(&store));
    let claim = journal.claim(&key()).await.unwrap();
    let shown = format!("{claim:?}");
    let turn = ours(claim);
    turn.finish(json!(secret)).await.unwrap();
    let saved = store.read(&key()).await.unwrap().unwrap();
    assert!(saved.text.contains(secret));
    let finished = journal.claim(&key()).await.unwrap();
    let shown = format!("{shown} {turn:?} {saved:?} {store:?} {journal:?} {finished:?}");
    assert!(!shown.contains(secret), "{shown}");
}

#[tokio::test]
async fn the_longest_times_are_only_very_long() {
    let (_folder, stores) = stores();
    for store in stores {
        let (mut journal, clock) = journal(store);
        (journal.lease, journal.keep) = (Duration::MAX, Duration::MAX);
        let turn = ours(journal.claim(&key()).await.unwrap());
        clock.advance(Duration::from_hours(24 * 365));
        let claim = journal.claim(&key()).await.unwrap();
        assert!(matches!(claim, Claim::Busy(_)));
        turn.finish(json!(1)).await.unwrap();
        let claim = journal.claim(&key()).await.unwrap();
        assert!(matches!(claim, Claim::Finished(answer) if answer == json!(1)));
        let session = "@dafx-writer@k1";
        journal.forget_session(session).await.unwrap();
        ours(journal.claim(&key()).await.unwrap());
    }
}

/// A step without a result of its own can end with null. That is an answer, too.
#[tokio::test]
async fn a_finished_step_without_a_value_does_not_run_again() {
    let (_folder, stores) = stores();
    for store in stores {
        let (journal, clock) = journal(store);
        let turn = ours(journal.claim(&key()).await.unwrap());
        turn.save(&Session::with_id("s1")).await.unwrap();
        turn.finish(json!(null)).await.unwrap();
        for _ in 0..2 {
            let claim = journal.claim(&key()).await.unwrap();
            assert!(
                matches!(&claim, Claim::Finished(answer) if answer.is_null()),
                "{claim:?}"
            );
            wait(&clock);
        }
    }
}

/// Else another worker finds nothing, and starts the work a second time beside the first worker.
#[tokio::test]
async fn a_note_stays_as_long_as_its_worker_has_the_right() {
    let (_folder, stores) = stores();
    for store in stores {
        let (mut journal, clock) = journal(store);
        journal.keep = Duration::from_secs(5);
        let first = ours(journal.claim(&key()).await.unwrap());
        for _ in 0..2 {
            clock.advance(Duration::from_secs(59));
            journal.purge().await.unwrap();
            let claim = journal.claim(&key()).await.unwrap();
            assert!(matches!(claim, Claim::Busy(_)), "{claim:?}");
            assert!(first.renew().await.unwrap());
        }
        // The answer needs no right any more.
        first.finish(json!("done")).await.unwrap();
        clock.advance(Duration::from_secs(6));
        journal.purge().await.unwrap();
        ours(journal.claim(&key()).await.unwrap());
    }
}
