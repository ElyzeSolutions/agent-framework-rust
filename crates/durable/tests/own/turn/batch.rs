//! Several operations in one delivery, as the scheduler gives them. It saves the state only after the last one.

use std::collections::BTreeMap;

use agent_framework_core::types::AgentResponse;
use agent_framework_durable::Runner;
use agent_framework_durable::durabletask::wire::{
    EntityBatchRequest, EntityBatchResult, OperationRequest, operation_action,
};

use super::*;

/// A clock that also goes back: each worker has its own one.
struct Shift {
    start: (std::time::Instant, SystemTime),
    micros: std::sync::atomic::AtomicU64,
}

impl Shift {
    fn new() -> Arc<Self> {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        // A full second, so a part of a millisecond stays one.
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(now.unwrap().as_secs());
        Arc::new(Self {
            start: (std::time::Instant::now(), start),
            micros: std::sync::atomic::AtomicU64::new(0),
        })
    }

    fn set(&self, time: Duration) {
        let micros = u64::try_from(time.as_micros()).unwrap();
        self.micros
            .store(micros, std::sync::atomic::Ordering::SeqCst);
    }

    fn passed(&self) -> Duration {
        Duration::from_micros(self.micros.load(std::sync::atomic::Ordering::SeqCst))
    }
}

impl agent_framework_core::Clock for Shift {
    fn now(&self) -> std::time::Instant {
        self.start.0 + self.passed()
    }

    fn wall(&self) -> SystemTime {
        self.start.1 + self.passed()
    }
}

/// An agent whose first request calls a tool, with its notes.
struct Desk {
    runner: Runner,
    note: Tool,
    client: FakeClient,
    store: Arc<Failing>,
    clock: Arc<Shift>,
    /// The inputs of the last signals that the entity sent to itself.
    signals: std::sync::Mutex<BTreeMap<String, String>>,
}

/// Its notes cannot be removed for a time.
struct Failing {
    notes: Arc<dyn JournalStore>,
    is_broken: std::sync::atomic::AtomicBool,
}

impl Default for Failing {
    fn default() -> Self {
        Self::new(Arc::new(MemoryJournal::new()))
    }
}

impl Failing {
    fn new(notes: Arc<dyn JournalStore>) -> Self {
        Self {
            notes,
            is_broken: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn set_broken(&self, is_broken: bool) {
        self.is_broken
            .store(is_broken, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether it has notes about a turn of the first conversation, or of the next one.
    async fn has(&self, turn: &str) -> bool {
        self.has_in("@dafx-agent@session", turn).await
    }

    async fn has_next(&self, turn: &str) -> bool {
        self.has_in("1@dafx-agent@session", turn).await
    }

    async fn has_in(&self, session: &str, turn: &str) -> bool {
        let key = TurnKey::new(session, turn);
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

    fn remove_session<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<()>> {
        if self.is_broken.load(std::sync::atomic::Ordering::SeqCst) {
            let error = Error::new(ErrorKind::Storage, "private");
            return Box::pin(async { Err(error) });
        }
        self.notes.remove_session(session)
    }

    fn purge(&self, now: SystemTime) -> BoxFuture<'_, Result<()>> {
        self.notes.purge(now)
    }
}

impl Desk {
    fn open() -> Self {
        let client = FakeClient::new([call("note"), say("one"), say("two")]);
        Self::with(client, Failing::default())
    }

    fn with(client: FakeClient, store: Failing) -> Self {
        let clock = Shift::new();
        let note = tool("note", &[], |_| "noted".to_owned());
        let store = Arc::new(store);
        let agent = ChatAgent::builder(client.clone())
            .name("agent")
            .tools(vec![note.clone()]);
        let journal = Journal::new(Arc::clone(&store) as _).with_clock(Arc::clone(&clock) as _);
        let mut tasks = agent_framework_durable::Tasks::new();
        DurableAgent::new(Arc::new(agent.build().unwrap()))
            .unwrap()
            .with_journal(journal)
            .with_clock(Arc::clone(&clock) as _)
            .register(&mut tasks)
            .unwrap();
        Self {
            runner: Runner::new(Arc::new(tasks)),
            note,
            client,
            store,
            clock,
            signals: std::sync::Mutex::default(),
        }
    }

    /// Gives these operations to the worker. A name with a `c` is a request with this id.
    async fn deliver(&self, state: Option<&str>, operations: &[&str]) -> EntityBatchResult {
        let operations = operations.iter().map(|name| {
            let request = json!({"message": "go", "correlationId": name}).to_string();
            let is_run = name.starts_with('c');
            let signal = self.signals.lock().unwrap().get(*name).cloned();
            OperationRequest {
                operation: if is_run { "run" } else { name }.to_owned(),
                input: if is_run { Some(request) } else { signal },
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
            let input = signal.input.clone().unwrap();
            let mut signals = self.signals.lock().unwrap();
            signals.insert(signal.name.clone(), input);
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
    let mut mark = None;
    for _ in 0..2 {
        let done = desk.deliver(None, &["c1", "delete"]).await;
        assert_eq!(done.actions.len(), 2);
        assert_eq!(desk.work(), (1, 2));
        assert!(desk.store.has("c1").await);
        mark = done.entity_state;
    }
    let batch = ["c2", "forget_notes"];
    let done = desk.deliver(mark.as_deref(), &batch).await;
    assert_eq!(done.actions.len(), 0);
    assert!(!desk.store.has("c1").await && desk.store.has_next("c2").await);
    // The same request in a new conversation is a new turn.
    let before = desk.work();
    desk.deliver(done.entity_state.as_deref(), &["c1"]).await;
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
        assert_eq!(done.actions.len(), 2);
        assert_eq!(desk.work(), (1, 3));
        saved = done.entity_state;
    }
    for _ in 0..2 {
        let batch = ["forget_notes", "c3"];
        let done = desk.deliver(saved.as_deref(), &batch).await;
        assert_eq!(done.actions.len(), 0);
        assert_eq!(desk.work(), (1, 4));
    }
    assert!(!desk.store.has("c1").await && desk.store.has_next("c3").await);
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
    let StateWrite::Replace(mark) = end.state else {
        panic!("the number of the conversation must stay");
    };
    let [signal, last] = end.signals.as_slice() else {
        panic!("{:?}", end.signals);
    };
    assert_eq!(signal.at, None);
    // The notes themselves live for a day.
    assert!(last.at.unwrap() > SystemTime::now() + Duration::from_hours(47));
    let mut forget = turn();
    forget.operation.clone_from(&signal.operation);
    forget.input.clone_from(&signal.input);
    forget.is_signal = true;
    forget.state = Some(mark);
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

/// A caller sends the request again, and it waits behind the delete. It belongs to a new conversation.
#[tokio::test]
async fn a_request_behind_a_delete_does_not_bring_the_old_conversation_back() {
    let desk = Desk::open();
    let first = desk.deliver(None, &["c1"]).await;
    assert_eq!(texts(&first), ["one"]);
    let again = desk
        .deliver(first.entity_state.as_deref(), &["delete", "c1"])
        .await;
    assert_eq!(texts(&again), ["two"]);
    let done = desk
        .deliver(again.entity_state.as_deref(), &["forget_notes"])
        .await;
    let state = done.entity_state.unwrap();
    assert!(state.contains("two") && !state.contains("one"), "{state}");
}

/// The signal and the turn after it come again. No clock says which notes are old: two workers have different ones, and a store counts
/// only milliseconds.
#[tokio::test]
async fn a_cleanup_that_comes_again_keeps_the_notes_of_the_new_turn() {
    let times = [
        (Duration::ZERO, Duration::from_micros(100)),
        (Duration::from_hours(1), Duration::ZERO),
    ];
    for (deleted, started) in times {
        let folder = tempfile::tempdir().unwrap();
        let files = agent_framework_durable::FileJournal::new(folder.path().join("notes"));
        let client = FakeClient::new([call("note"), say("one"), call("note"), say("two")]);
        let desk = Desk::with(client, Failing::new(Arc::new(files.unwrap())));
        desk.clock.set(deleted);
        let state = desk.deliver(None, &["c1"]).await.entity_state;
        let saved = desk.deliver(state.as_deref(), &["delete"]).await;
        desk.clock.set(started);
        for _ in 0..2 {
            let saved = saved.entity_state.as_deref();
            let done = desk.deliver(saved, &["forget_notes", "c2"]).await;
            assert_eq!(texts(&done), ["two"]);
            assert_eq!(desk.work(), (2, 4), "{deleted:?} {started:?}");
        }
    }
}

/// A deleted conversation leaves only its number, and that goes away too, but never under a new conversation.
#[tokio::test]
async fn the_mark_of_a_deleted_conversation_goes_after_its_time() {
    let desk = Desk::open();
    let first = desk.deliver(None, &["c1", "delete"]).await.entity_state;
    let mark = first.as_deref().unwrap();
    assert!(!mark.contains("one") && mark.len() < 300, "{mark}");
    let end = ["forget_notes", "forget_deletion"];
    let gone = desk.deliver(Some(mark), &end).await;
    assert_eq!((gone.entity_state, gone.actions.len()), (None, 0));

    let second = desk.deliver(Some(mark), &["c2"]).await.entity_state;
    let kept = desk.deliver(second.as_deref(), &["forget_deletion"]).await;
    assert_eq!(kept.entity_state, second);

    // The end of the first mark comes after the second delete.
    let old = desk.signals.lock().unwrap().clone();
    let third = desk.deliver(second.as_deref(), &["delete"]).await;
    let new = std::mem::replace(&mut *desk.signals.lock().unwrap(), old);
    let third = third.entity_state;
    let kept = desk.deliver(third.as_deref(), &["forget_deletion"]).await;
    assert_eq!(kept.entity_state, third);
    *desk.signals.lock().unwrap() = new;
    let gone = desk.deliver(third.as_deref(), &["forget_deletion"]).await;
    assert_eq!(gone.entity_state, None);
}

/// A removal must not touch the notes that a turn needs. Such a signal is no signal of this program.
#[tokio::test]
async fn the_notes_of_a_conversation_that_is_not_deleted_stay() {
    let desk = Desk::open();
    let state = desk.deliver(None, &["c1"]).await.entity_state;
    let signal = json!({"generation": 0}).to_string();
    let signals = [("forget_notes".to_owned(), signal)];
    *desk.signals.lock().unwrap() = signals.into();
    desk.deliver(state.as_deref(), &["forget_notes"]).await;
    assert!(desk.store.has("c1").await);
}

/// A conversation that nobody uses ends in the same way.
#[tokio::test]
async fn the_end_of_the_time_to_live_leaves_the_mark_too() {
    let clock = Shift::new();
    let agent = ChatAgent::builder(FakeClient::default()).name("agent");
    let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
    let agent = agent
        .with_journal(Journal::new(Arc::new(MemoryJournal::new())))
        .with_time_to_live(Duration::from_hours(1))
        .with_clock(Arc::clone(&clock) as _);
    let StateWrite::Replace(state) = agent.call(turn()).await.unwrap().state else {
        panic!("the state must be saved");
    };
    clock.set(Duration::from_hours(2));
    let mut check = turn();
    check.operation = "CheckAndDeleteIfExpired".to_owned();
    check.state = Some(state);
    let end = agent.call(check).await.unwrap();
    let StateWrite::Replace(mark) = &end.state else {
        panic!("{end:?}");
    };
    assert!(!mark.contains("private go"), "{mark}");
    let names: Vec<_> = end.signals.iter().map(|one| &*one.operation).collect();
    assert_eq!(names, ["forget_notes", "forget_deletion"]);
}

/// The address is free again after a delete. The source brings no number of its own.
#[tokio::test]
async fn an_old_conversation_can_move_to_the_address_of_a_deleted_one() {
    let desk = Desk::open();
    let mark = desk.deliver(None, &["c1", "delete"]).await.entity_state;
    let source = json!({
        "schemaVersion": "1.1.0",
        "data": {"conversationHistory": []},
        "extensionData": {"agentFrameworkRust.generation": {"version": 1, "number": 7}},
    });
    let digest = agent_framework_durable::state::snapshot_digest(source.as_object().unwrap());
    let order = json!({
        "source": source,
        "sourceDigest": digest,
        "sourceSessionId": "@agent@old",
        "destinationSessionId": "@dafx-agent@session",
        "migrationId": "migration",
        "ownershipTransferId": "transfer",
    });
    let signals = [("migrate".to_owned(), order.to_string())];
    desk.signals.lock().unwrap().extend(signals);
    let moved = desk.deliver(mark.as_deref(), &["migrate", "c1"]).await;
    assert_eq!(desk.work(), (1, 3));
    assert!(moved.entity_state.unwrap().contains("migration"));
    assert!(desk.store.has_next("c1").await);
}
