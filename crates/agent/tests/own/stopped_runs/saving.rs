//! The save of a stopped run: in a store outside of the session, when it fails, and when somebody leaves during the save.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::Error;
use agent_framework_core::{BoxFuture, HistoryStore};

use super::*;
use crate::support::Noting;

/// What the store does with a save.
#[derive(Clone, Copy, PartialEq)]
enum Work {
    Good,
    Fails,
    Waits,
}

/// A store that is not in the session.
#[derive(Clone)]
struct Database {
    messages: Arc<Mutex<Vec<Message>>>,
    work: Arc<Mutex<Work>>,
    saves: Arc<AtomicUsize>,
}

impl Database {
    fn new(work: Work) -> Self {
        Self {
            messages: Arc::default(),
            work: Arc::new(Mutex::new(work)),
            saves: Arc::default(),
        }
    }

    fn repair(&self) {
        *self.work.lock().unwrap() = Work::Good;
    }

    fn texts(&self) -> Vec<String> {
        describe(&*self.messages.lock().unwrap())
    }
}

impl HistoryStore for Database {
    fn id(&self) -> &'static str {
        "database"
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        let messages = self.messages.lock().unwrap().clone();
        Box::pin(std::future::ready(Ok(messages)))
    }

    fn save<'a>(&'a self, _: &'a Session, new: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        self.saves.fetch_add(1, Ordering::SeqCst);
        let work = *self.work.lock().unwrap();
        Box::pin(async move {
            match work {
                Work::Good => self.messages.lock().unwrap().extend_from_slice(new),
                Work::Fails => return Err(Error::new(ErrorKind::Storage, "the disk is full")),
                Work::Waits => pending().await,
            }
            Ok(())
        })
    }
}

fn with_store(client: &FakeClient, store: &Database, saves_each_call: bool) -> ChatAgent {
    let agent = ChatAgent::builder(client.clone()).save_stopped_runs(true);
    let agent = agent.provider(History::new(store.clone()));
    agent.save_each_call(saves_each_call).build().unwrap()
}

const EXPECTED: [&str; 4] = [
    "user:text:a",
    "assistant:text:half",
    "user:text:next",
    "assistant:text:good",
];

#[tokio::test]
async fn a_store_gets_each_message_once() {
    for (end, saves_each_call) in WAYS {
        let client = FakeClient::new([cut(half("half")), say("good").into()]);
        let store = Database::new(Work::Good);
        let agent = with_store(&client, &store, saves_each_call);
        let (session, stop) = (Session::new(), StopToken::new());
        let run = agent.run("a").session(&session).stop(&stop);
        read_and_end(run.stream(), end, &stop, |update| !update.text().is_empty()).await;
        let is_saved = end == End::Stop;
        assert_eq!(store.texts().len(), if is_saved { 2 } else { 0 });
        in_time(agent.run("next").session(&session)).await.unwrap();
        assert_eq!(store.texts(), EXPECTED, "{end:?} {saves_each_call}");
    }
}

/// The caller gets the error of the stop, and the next run saves what is missing.
#[tokio::test]
async fn a_failed_save_loses_nothing() {
    for work in [Work::Fails, Work::Waits] {
        for saves_each_call in [false, true] {
            let client = FakeClient::new([cut(half("half")), say("good").into()]);
            let store = Database::new(work);
            let agent = with_store(&client, &store, saves_each_call);
            let (session, stop) = (Session::new(), StopToken::new());
            let run = agent.run("a").session(&session).stop(&stop);
            let mut stream = run.stream();
            in_time(stream.next()).await.unwrap().unwrap();
            stop.stop("the button");
            if work == Work::Fails {
                let error = in_time(stream.finish()).await.unwrap_err();
                assert_eq!(error.kind(), ErrorKind::Cancelled);
            } else {
                // The person closes the window while the store works.
                read_until(&mut stream, || store.saves.load(Ordering::SeqCst) == 1).await;
                drop(stream);
            }
            store.repair();
            in_time(agent.run("next").session(&session)).await.unwrap();
            assert_eq!(store.texts(), EXPECTED);
        }
    }
}

/// The answer was complete, and the reader left before the store had it.
#[tokio::test]
async fn a_whole_answer_stays_when_the_reader_leaves_during_the_save() {
    for saves_each_call in [false, true] {
        let client = FakeClient::new([say("half"), say("good")]);
        let store = Database::new(Work::Waits);
        let agent = with_store(&client, &store, saves_each_call);
        let session = Session::new();
        let mut stream = agent.run("a").session(&session).stream();
        read_until(&mut stream, || store.saves.load(Ordering::SeqCst) == 1).await;
        drop(stream);
        store.repair();
        in_time(agent.run("next").session(&session)).await.unwrap();
        assert_eq!(store.texts(), EXPECTED, "{saves_each_call}");
        let messages = store.messages.lock().unwrap();
        assert_eq!(marked(&messages), [false, saves_each_call, false, false]);
    }
}

/// As after a good run, the other providers see the question and the answer.
#[tokio::test]
async fn the_providers_hear_of_a_stop() {
    let client = FakeClient::new([cut(half("half"))]);
    let log = Log::default();
    let agent = builder(&client).provider(Noting::new("memory", &log));
    let agent = agent.build().unwrap();
    let (session, stop) = (Session::new(), StopToken::new());
    let run = agent.run("a").session(&session).stop(&stop);
    read_and_end(run.stream(), End::Stop, &stop, |update| {
        !update.text().is_empty()
    })
    .await;
    assert_eq!(log.take().last().unwrap(), "memory after");
}
