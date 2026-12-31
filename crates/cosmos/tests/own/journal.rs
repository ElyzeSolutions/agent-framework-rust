//! Notes about unfinished durable turns.

/// The rules that each store of a journal keeps. The crate of the journal has the same file for its own stores.
#[path = "../../../durable/tests/own/journal/rules.rs"]
mod rules;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Clock;
use agent_framework_core::types::ErrorKind;
use agent_framework_cosmos::{CosmosJournal, Environment};
use agent_framework_durable::Journal;
use agent_framework_durable::journal::{Claim, JournalNote, JournalStore, TurnJournal, TurnKey};
use agent_framework_testkit::ManualClock;
use serde_json::{Value, json};

use crate::support::{Fake, Seen, Trouble};

fn store(fake: &Fake) -> CosmosJournal {
    let builder = CosmosJournal::builder()
        .client(fake.client())
        .environment(Environment::empty());
    let builder = builder.database("db1").container("notes");
    builder.build().unwrap()
}

/// The stores for the rules. The second one has many small parts and pages.
fn stores() -> (Vec<Fake>, Vec<Arc<dyn JournalStore>>) {
    let fakes = vec![Fake::new(), Fake::new()];
    fakes[1].set_parts(3);
    fakes[1].set_page(1);
    let stores = fakes.iter().map(|fake| Arc::new(store(fake)) as _);
    let stores = stores.collect();
    (fakes, stores)
}

fn journal(store: Arc<dyn JournalStore>) -> (Journal, ManualClock) {
    let clock = ManualClock::new();
    let journal = Journal::new(store).with_clock(Arc::new(clock.clone()));
    (journal, clock)
}

fn key() -> TurnKey {
    TurnKey::new("@dafx-writer@k1", "c1")
}

fn ours(claim: Claim) -> Arc<TurnJournal> {
    match claim {
        Claim::Ours(turn) => turn,
        other => panic!("{other:?}"),
    }
}

/// The right of a dead worker is over.
fn wait(clock: &ManualClock) {
    clock.advance(Duration::from_secs(61));
}

fn note(clock: &ManualClock, text: &str, rest: Duration) -> JournalNote {
    JournalNote {
        text: text.to_owned(),
        expires: clock.wall() + rest,
    }
}

const HOUR: Duration = Duration::from_hours(1);

#[tokio::test]
async fn a_note_is_one_document_with_an_end_and_without_a_name() {
    let fake = Fake::new();
    let clock = ManualClock::new();
    let key = TurnKey::new("@dafx-clerk@private/key", "private?turn");
    let store = store(&fake);
    let first = store.write(&key, None, note(&clock, "{}", HOUR)).await;
    assert!(first.unwrap().is_some());
    let spec = fake.spec("notes");
    assert_eq!(spec["partitionKey"]["paths"], json!(["/session"]));
    assert_eq!(spec["defaultTtl"], -1);
    let documents = fake.documents("notes");
    let [document] = documents.as_slice() else {
        panic!("one document: {documents:?}");
    };
    assert!(!document.to_string().contains("private"));
    assert_eq!(document["text"], "{}");
    let rest = document["ttl"].as_u64().unwrap();
    assert!((3_590..=3_601).contains(&rest), "{rest}");
}

/// The service takes 2 MB. A note above it must not look like a lost connection.
#[tokio::test]
async fn a_note_that_is_too_large_says_so_and_sends_nothing() {
    let fake = Fake::new();
    let clock = ManualClock::new();
    let text = "x".repeat(2 * 1024 * 1024);
    let store = store(&fake);
    let written = store.write(&key(), None, note(&clock, &text, HOUR)).await;
    let error = written.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("2093056"), "{error}");
    assert_eq!(fake.seen().len(), 0);
}

/// A worker goes on with an old turn between the query of a purge and its deletion.
#[tokio::test]
async fn a_purge_does_not_remove_a_note_that_somebody_wrote_again() {
    let fake = Fake::new();
    let clock = ManualClock::new();
    let store = store(&fake);
    let keys: Vec<_> = (0..70).map(|n| TurnKey::new("s", n.to_string())).collect();
    for key in &keys {
        let written = store.write(key, None, note(&clock, "old", HOUR)).await;
        written.unwrap().unwrap();
    }
    clock.advance(HOUR * 2);
    let is_deletion = |seen: &Seen| seen.is_batch() && !seen.operations("Delete").is_empty();
    let rewrite = |fake: &Fake| {
        let mut documents = fake.documents("notes");
        let mut one = documents.remove(0);
        one["text"] = Value::from("new");
        fake.put("notes", one);
    };
    fake.trouble(is_deletion, Trouble::Before(Box::new(rewrite)));
    store.purge(clock.wall()).await.unwrap();
    let left = fake.documents("notes");
    let texts: Vec<_> = left.iter().map(|one| &one["text"]).collect();
    assert_eq!(texts, ["new"]);
}

/// The first answer is lost, so the second deletion finds nothing.
#[tokio::test(start_paused = true)]
async fn a_removal_with_a_lost_answer_is_done() {
    let fake = Fake::new();
    let clock = ManualClock::new();
    let store = store(&fake);
    for turn in ["1", "2"] {
        let key = TurnKey::new("s", turn);
        store
            .write(&key, None, note(&clock, "", HOUR))
            .await
            .unwrap();
    }
    let is_deletion = |seen: &Seen| seen.is_batch() && !seen.operations("Delete").is_empty();
    fake.trouble(is_deletion, Trouble::LostAnswer);
    store
        .remove_session("s", clock.wall() + HOUR)
        .await
        .unwrap();
    assert_eq!(fake.documents("notes").len(), 0);
    store.remove(&TurnKey::new("s", "1")).await.unwrap();
}

/// Other documents of the program can be in the container.
#[tokio::test]
async fn a_document_of_another_kind_stays() {
    let fake = Fake::new();
    let clock = ManualClock::new();
    let store = store(&fake);
    let key = TurnKey::new("s", "1");
    store
        .write(&key, None, note(&clock, "", HOUR))
        .await
        .unwrap();
    let mut other = fake.documents("notes").remove(0);
    other["id"] = "other".into();
    other["kind"] = "other".into();
    fake.put("notes", other);
    clock.advance(HOUR * 2);
    store.purge(clock.wall()).await.unwrap();
    store
        .remove_session("s", clock.wall() + HOUR)
        .await
        .unwrap();
    assert_eq!(fake.documents("notes").len(), 1);
}

/// Without a container nobody may think that there is no note.
#[tokio::test]
async fn a_missing_container_is_an_error() {
    let fake = Fake::new();
    let store = store(&fake);
    assert!(store.read(&key()).await.unwrap().is_none());
    fake.delete_table("notes");
    store.read(&key()).await.unwrap_err();
}

/// Run it with `--ignored` and the variables `AZURE_COSMOS_*` of an account or an emulator. It leaves an empty container.
#[tokio::test]
#[ignore = "needs an Azure Cosmos DB account or its emulator"]
async fn the_journal_works_on_the_service() {
    let store = CosmosJournal::builder().container("agent-framework-rust-notes");
    let store = Arc::new(store.build().unwrap());
    let (journal, clock) = journal(Arc::clone(&store) as _);
    let session = format!("test-{:?}", std::time::SystemTime::now());
    let key = TurnKey::new(session.as_str(), "turn");
    let first = ours(journal.claim(&key).await.unwrap());
    assert!(matches!(journal.claim(&key).await.unwrap(), Claim::Busy(_)));
    wait(&clock);
    let second = ours(journal.claim(&key).await.unwrap());
    assert!(!first.renew().await.unwrap());
    second.finish(json!({"text": "done"})).await.unwrap();
    let end = journal.claim(&key).await.unwrap();
    assert!(matches!(end, Claim::Finished(answer) if answer == json!({"text": "done"})));
    let other = TurnKey::new(session.as_str(), "other");
    ours(journal.claim(&other).await.unwrap());
    journal.forget(&key).await.unwrap();
    assert!(store.read(&key).await.unwrap().is_none());
    clock.advance(Duration::from_hours(25));
    journal.purge().await.unwrap();
    assert!(store.read(&other).await.unwrap().is_none());
    ours(journal.claim(&other).await.unwrap());
    journal
        .forget_session(&session, clock.wall())
        .await
        .unwrap();
    assert!(store.read(&other).await.unwrap().is_none());
}
