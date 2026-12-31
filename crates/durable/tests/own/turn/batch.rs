//! Several operations in one delivery, as the scheduler gives them. It saves the state only after the last one.

use agent_framework_core::types::AgentResponse;
use agent_framework_durable::Runner;
use agent_framework_durable::durabletask::wire::{
    EntityBatchRequest, EntityBatchResult, OperationRequest, operation_action,
};

use super::*;

/// An agent whose first request calls a tool, with its notes.
struct Desk {
    runner: Runner,
    note: Tool,
    client: FakeClient,
    store: Arc<Failing>,
    /// The input of the last signal that the entity sent to itself.
    end: std::sync::Mutex<Option<String>>,
}

/// Its notes cannot be removed for a time.
#[derive(Default)]
struct Failing {
    notes: MemoryJournal,
    is_broken: std::sync::atomic::AtomicBool,
}

impl Failing {
    fn set_broken(&self, is_broken: bool) {
        self.is_broken
            .store(is_broken, std::sync::atomic::Ordering::SeqCst);
    }

    async fn has(&self, turn: &str) -> bool {
        let key = TurnKey::new("@dafx-agent@session", turn);
        self.notes.read(&key).await.unwrap().is_some()
    }
}

impl JournalStore for Failing {
    fn read<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<Option<SavedNote>>> {
        self.notes.read(key)
    }

    fn write<'a>(
        &'a self,
        key: &'a TurnKey,
        expected: Option<&'a str>,
        note: JournalNote,
    ) -> BoxFuture<'a, Result<Option<String>>> {
        self.notes.write(key, expected, note)
    }

    fn remove<'a>(&'a self, key: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        self.notes.remove(key)
    }

    fn remove_session<'a>(
        &'a self,
        session: &'a str,
        expires: SystemTime,
    ) -> BoxFuture<'a, Result<()>> {
        if self.is_broken.load(std::sync::atomic::Ordering::SeqCst) {
            let error = Error::new(ErrorKind::Storage, "private");
            return Box::pin(async { Err(error) });
        }
        self.notes.remove_session(session, expires)
    }

    fn purge(&self, now: SystemTime) -> BoxFuture<'_, Result<()>> {
        self.notes.purge(now)
    }
}

impl Desk {
    fn open() -> Self {
        let client = FakeClient::new([call("note"), say("one"), say("two")]);
        let note = tool("note", &[], |_| "noted".to_owned());
        let store = Arc::new(Failing::default());
        let agent = ChatAgent::builder(client.clone())
            .name("agent")
            .tools(vec![note.clone()]);
        let mut tasks = agent_framework_durable::Tasks::new();
        DurableAgent::new(Arc::new(agent.build().unwrap()))
            .unwrap()
            .with_journal(Journal::new(Arc::clone(&store) as _))
            .register(&mut tasks)
            .unwrap();
        Self {
            runner: Runner::new(Arc::new(tasks)),
            note,
            client,
            store,
            end: std::sync::Mutex::default(),
        }
    }

    /// Gives these operations to the worker. A name with a `c` is a request with this id.
    async fn deliver(&self, state: Option<&str>, operations: &[&str]) -> EntityBatchResult {
        let operations = operations.iter().map(|name| {
            let request = json!({"message": "go", "correlationId": name}).to_string();
            let is_run = name.starts_with('c');
            let end = self.end.lock().unwrap().clone();
            let end = end.filter(|_| *name == "forget_notes");
            OperationRequest {
                operation: if is_run { "run" } else { name }.to_owned(),
                input: if is_run { Some(request) } else { end },
                ..OperationRequest::default()
            }
        });
        let batch = EntityBatchRequest {
            instance_id: "@dafx-agent@session".to_owned(),
            entity_state: state.map(str::to_owned),
            operations: operations.collect(),
            ..EntityBatchRequest::default()
        };
        let done = in_time(self.runner.entity(batch)).await.unwrap();
        for action in &done.actions {
            let Some(operation_action::OperationActionType::SendSignal(signal)) =
                &action.operation_action_type
            else {
                panic!("{action:?}");
            };
            assert_eq!(signal.instance_id, "@dafx-agent@session");
            assert_eq!(signal.name, "forget_notes");
            self.end.lock().unwrap().clone_from(&signal.input);
        }
        done
    }

    /// The runs of the tool and the calls of the model.
    fn work(&self) -> (u32, usize) {
        (self.note.call_count(), self.client.calls())
    }
}

fn texts(done: &EntityBatchResult) -> Vec<String> {
    let results = done.results.iter().filter_map(|one| {
        use agent_framework_durable::durabletask::wire::operation_result::ResultType;
        let Some(ResultType::Success(success)) = &one.result_type else {
            panic!("{:?}", one.result_type);
        };
        success.result.clone()
    });
    results
        .map(|text| {
            let answer: AgentResponse = serde_json::from_str(&text).unwrap();
            answer.text()
        })
        .collect()
}

/// The worker dies after the last operation, before the scheduler has the state. So the second turn proves nothing about the first.
#[tokio::test]
async fn a_turn_whose_batch_got_lost_is_not_done_again() {
    let desk = Desk::open();
    let first = desk.deliver(None, &["c1", "c2"]).await;
    assert_eq!(texts(&first), ["one", "two"]);
    let again = desk.deliver(None, &["c1", "c2"]).await;
    assert_eq!(texts(&again), ["one", "two"]);
    assert_eq!(desk.work(), (1, 3));
    // Now the scheduler has the state, and with it the proof of both turns.
    desk.deliver(again.entity_state.as_deref(), &["c3"]).await;
    let left = [
        desk.store.has("c1").await,
        desk.store.has("c2").await,
        desk.store.has("c3").await,
    ];
    assert_eq!(left, [false, false, true]);
}

/// The delete is not saved either, so the notes must stay a moment longer. They go away with a signal of the entity to itself.
#[tokio::test]
async fn a_delete_in_the_batch_of_a_turn_removes_its_notes_later() {
    let desk = Desk::open();
    for _ in 0..2 {
        let done = desk.deliver(None, &["c1", "delete"]).await;
        assert_eq!((done.entity_state, done.actions.len()), (None, 1));
        assert_eq!(desk.work(), (1, 2));
    }
    // A turn before the signal is not saved, so the signal comes again.
    let waits = desk.deliver(None, &["c2", "forget_notes"]).await;
    assert_eq!(waits.actions.len(), 1);
    assert!(desk.store.has("c1").await);
    let state = waits.entity_state;
    let done = desk.deliver(state.as_deref(), &["forget_notes"]).await;
    assert_eq!((done.entity_state, done.actions.len()), (state, 0));
    assert!(!desk.store.has("c1").await && desk.store.has("c2").await);
    // The same request in a new conversation is a new turn.
    let before = desk.work();
    desk.deliver(None, &["c1"]).await;
    assert_eq!(desk.work(), (before.0, before.1 + 1));
}

/// The delivery gets lost after the turn. When it comes again, the delete or the signal comes before the turn again.
#[tokio::test]
async fn a_delete_does_not_remove_the_notes_of_the_turn_after_it() {
    let desk = Desk::open();
    let state = desk.deliver(None, &["c1"]).await.entity_state;
    let mut saved = None;
    for _ in 0..2 {
        let done = desk.deliver(state.as_deref(), &["delete", "c2"]).await;
        assert_eq!(done.actions.len(), 1);
        assert_eq!(desk.work(), (1, 3));
        saved = done.entity_state;
    }
    for _ in 0..2 {
        let batch = ["forget_notes", "c3"];
        let done = desk.deliver(saved.as_deref(), &batch).await;
        assert_eq!(done.actions.len(), 0);
        assert_eq!(desk.work(), (1, 4));
    }
    assert!(!desk.store.has("c1").await && desk.store.has("c3").await);
}

/// The old answer would come back with the same request, and with it the old conversation. So the scheduler gives the signal out again
/// until the store works.
#[tokio::test(start_paused = true)]
async fn the_signal_after_a_delete_comes_again_until_the_notes_are_gone() {
    use agent_framework_durable::worker::Fault;

    let store = Arc::new(Failing::default());
    let agent = ChatAgent::builder(FakeClient::default()).name("agent");
    let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
    let agent = agent.with_journal(Journal::new(Arc::clone(&store) as _));
    let StateWrite::Replace(state) = agent.call(turn()).await.unwrap().state else {
        panic!("the state must be saved");
    };
    store.set_broken(true);
    let mut delete = turn();
    delete.operation = "delete".to_owned();
    delete.state = Some(state);
    let end = agent.call(delete).await.unwrap();
    assert_eq!(end.state, StateWrite::Delete);
    let [signal] = end.signals.as_slice() else {
        panic!("{:?}", end.signals);
    };
    assert_eq!(signal.at, None);
    let mut forget = turn();
    forget.operation.clone_from(&signal.operation);
    forget.input.clone_from(&signal.input);
    forget.is_signal = true;
    for _ in 0..2 {
        let end = agent.call(forget.clone()).await;
        assert!(matches!(end, Err(Fault::Redeliver)));
    }
    assert!(store.has("c1").await);
    store.set_broken(false);
    let end = agent.call(forget).await.unwrap();
    assert_eq!((end.state, end.signals.len()), (StateWrite::Keep, 0));
    assert!(!store.has("c1").await);
}
