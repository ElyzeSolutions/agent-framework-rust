//! Stores of messages, with and without checkpoints.

use std::sync::Mutex;

use agent_framework_core::transcript::CharacterEstimate;
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{
    BoxFuture, Checkpoint, HistoryBudget, HistoryStore, LoadedHistory, Session,
};

/// Has only what each store must have.
#[derive(Default)]
struct Plain(Mutex<Vec<Message>>);

impl HistoryStore for Plain {
    fn id(&self) -> &'static str {
        "plain"
    }

    fn load<'a>(&'a self, _: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        let messages = self.0.lock().unwrap().clone();
        Box::pin(std::future::ready(Ok(messages)))
    }

    fn save<'a>(&'a self, _: &'a Session, messages: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().extend_from_slice(messages);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// Keeps one checkpoint, and writes down the texts of the messages that it read.
#[derive(Default)]
struct WithCheckpoint {
    plain: Plain,
    checkpoint: Mutex<Option<Checkpoint>>,
    read: Mutex<Vec<String>>,
}

impl HistoryStore for WithCheckpoint {
    fn id(&self) -> &'static str {
        "with_checkpoint"
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.plain.load(session)
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        self.plain.save(session, messages)
    }

    fn load_recent<'a>(
        &'a self,
        _: &'a Session,
        budget: Option<&'a HistoryBudget>,
    ) -> BoxFuture<'a, Result<LoadedHistory>> {
        let checkpoint = self.checkpoint.lock().unwrap().clone();
        let mut loaded = LoadedHistory::new(Vec::new());
        let mut free = budget.map_or(u64::MAX, |budget| budget.tokens);
        for message in self.plain.0.lock().unwrap().iter().rev() {
            let through = checkpoint.as_ref().map(|checkpoint| &checkpoint.through);
            if through.is_some() && message.message_id.as_ref() == through {
                break;
            }
            let count = budget.map_or(0, |budget| budget.tokenizer.count(&message.text()));
            if count > free {
                loaded.is_cut = true;
                break;
            }
            free -= count;
            self.read.lock().unwrap().push(message.text());
            loaded.messages.insert(0, message.clone());
        }
        loaded.checkpoint = checkpoint;
        Box::pin(std::future::ready(Ok(loaded)))
    }

    fn save_checkpoint<'a>(
        &'a self,
        _: &'a Session,
        checkpoint: &'a Checkpoint,
    ) -> BoxFuture<'a, Result<bool>> {
        *self.checkpoint.lock().unwrap() = Some(checkpoint.clone());
        Box::pin(std::future::ready(Ok(true)))
    }
}

fn messages(ids: &[&str]) -> Vec<Message> {
    let message = |id: &&str| Message::user(*id).with_id(*id);
    ids.iter().map(message).collect()
}

fn checkpoint() -> Checkpoint {
    Checkpoint::new(vec![Message::assistant("a and b")], "b")
}

#[tokio::test]
async fn a_store_without_checkpoints_works_unchanged() {
    let (store, session) = (Plain::default(), Session::new());
    let store: &dyn HistoryStore = &store;
    store
        .save(&session, &messages(&["a", "b", "c"]))
        .await
        .unwrap();
    assert!(
        !store
            .save_checkpoint(&session, &checkpoint())
            .await
            .unwrap()
    );
    let budget = HistoryBudget::new(1, CharacterEstimate);
    let loaded = store.load_recent(&session, Some(&budget)).await.unwrap();
    assert_eq!(loaded, LoadedHistory::new(messages(&["a", "b", "c"])));
    assert!(!loaded.is_cut);
}

#[tokio::test]
async fn a_store_with_a_checkpoint_reads_only_the_messages_after_it() {
    let (store, session) = (WithCheckpoint::default(), Session::new());
    store
        .save(&session, &messages(&["a", "b", "c", "d"]))
        .await
        .unwrap();
    assert!(
        store
            .save_checkpoint(&session, &checkpoint())
            .await
            .unwrap()
    );
    let loaded = store.load_recent(&session, None).await.unwrap();
    assert_eq!(loaded.checkpoint, Some(checkpoint()));
    assert_eq!(
        (loaded.messages, loaded.is_cut),
        (messages(&["c", "d"]), false)
    );
    assert_eq!(*store.read.lock().unwrap(), ["d", "c"]);
    assert_eq!(
        store.load(&session).await.unwrap().len(),
        4,
        "nothing is lost"
    );

    let budget = HistoryBudget::new(1, CharacterEstimate);
    let loaded = store.load_recent(&session, Some(&budget)).await.unwrap();
    assert_eq!((loaded.messages, loaded.is_cut), (messages(&["d"]), true));
}

#[test]
fn a_checkpoint_is_plain_json() {
    let line = serde_json::to_string(&checkpoint()).unwrap();
    assert_eq!(
        serde_json::from_str::<Checkpoint>(&line).unwrap(),
        checkpoint()
    );
}
