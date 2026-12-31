//! A second worker does the turn again, and the events of both come to one reader.

use agent_framework_core::types::AgentResponseUpdate;

use super::*;

struct Desk {
    room: Room,
    live: Arc<MemoryLive>,
    handle: RunHandle,
    key: TurnKey,
}

impl Desk {
    /// A turn that no worker does, so the test writes its events.
    fn open(limit: usize) -> Self {
        let live = Arc::new(MemoryLive::new().with_limit(limit));
        let room = Room::open(Arc::clone(&live) as _, &FakeClient::default(), Vec::new());
        let address = room.agent().create_session().address().unwrap().unwrap();
        let handle = room.agent().handle(address, "t").unwrap();
        let key = TurnKey::new(handle.address().entity().unwrap().to_string(), "t");
        Self {
            room,
            live,
            handle,
            key,
        }
    }

    async fn push(&self, events: Vec<LiveEvent>) {
        self.live.push(&self.key, events).await.unwrap();
    }

    /// The first events that a reader gets, and its place after them.
    async fn read(&self, after: Option<String>, count: usize) -> (Vec<String>, String) {
        let updates = self.handle.updates(after).take(count);
        let updates: Vec<_> = in_time(updates.map(|one| one.unwrap()).collect()).await;
        let words = updates.iter().map(|one| word(&one.kind)).collect();
        (words, updates.last().unwrap().cursor.clone())
    }
}

fn text(text: &str) -> LiveKind {
    LiveKind::Update(Box::new(AgentResponseUpdate::text_part(text)))
}

/// The worker with this number in the turn.
fn events(order: u64, kinds: Vec<LiveKind>) -> Vec<LiveEvent> {
    let event = |kind| LiveEvent::new(format!("run-{order}"), kind).with_order(order);
    kinds.into_iter().map(event).collect()
}

/// The reader was away, and the store did not keep the start of the new run. The reader must hear of the start all the same, because its
/// old text is worth nothing.
#[tokio::test]
async fn a_reader_changes_to_a_new_run_without_its_start() {
    let desk = Desk::open(3);
    desk.push(events(1, vec![LiveKind::Started, text("old ")]))
        .await;
    let (words, cursor) = desk.read(None, 2).await;
    assert_eq!(words, ["<start>", "old "]);
    let new = vec![
        LiveKind::Started,
        text("a "),
        text("b "),
        text("c"),
        LiveKind::Ended,
    ];
    desk.push(events(2, new)).await;
    let (words, place) = desk.read(Some(cursor.clone()), 2).await;
    assert_eq!(words, ["<start>", "<missing>"]);
    assert_eq!(seen(&desk.handle, Some(place)).await, ["b ", "c", "<end>"]);
    let all = ["<start>", "<missing>", "b ", "c", "<end>"];
    assert_eq!(seen(&desk.handle, Some(cursor.clone())).await, all);
    // Also after the first of them, a reader that comes back loses nothing.
    let (_, place) = desk.read(Some(cursor), 1).await;
    assert_eq!(seen(&desk.handle, Some(place)).await, all[1..]);
    drop(desk.room);
}

/// The first worker lost the turn and is slow. Its start comes after the one of the second worker.
#[tokio::test]
async fn a_late_start_of_an_older_run_does_not_take_the_reader_back() {
    let desk = Desk::open(100);
    desk.push(events(2, vec![LiveKind::Started, text("new ")]))
        .await;
    let late = vec![LiveKind::Started, text("late"), LiveKind::Ended];
    desk.push(events(1, late)).await;
    desk.push(events(2, vec![text("text"), LiveKind::Ended]))
        .await;
    let all = ["<start>", "new ", "text", "<end>"];
    assert_eq!(seen(&desk.handle, None).await, all);
    let (_, cursor) = desk.read(None, 2).await;
    assert_eq!(seen(&desk.handle, Some(cursor)).await, ["text", "<end>"]);
}

/// The events of two real runs of one turn are in order: with notes and without them.
#[tokio::test]
async fn a_worker_numbers_its_runs() {
    use agent_framework_durable::durabletask::EntityId;
    use agent_framework_durable::worker::{EntityCall, EntityHandler};
    use agent_framework_durable::{Journal, MemoryJournal};

    for has_notes in [false, true] {
        let started = Arc::new(Notify::new());
        let model = FakeClient::new(["c1", "c2"].map(|id| {
            let call = agent_framework_core::types::FunctionCall::new(id, "wait", "{}");
            agent_framework_testkit::answer(vec![Content::from(call)])
        }));
        let live = Arc::new(MemoryLive::new());
        let journal = Journal::new(Arc::new(MemoryJournal::new()));
        let agent = ChatAgent::builder(model)
            .name("poet")
            .tools(vec![endless(&started)]);
        let agent = DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap();
        let mut agent = agent.with_live(Arc::clone(&live) as _);
        if has_notes {
            agent = agent.with_journal(journal);
        }
        let entity = EntityId::new("dafx-poet", "s").unwrap();
        let request = json!({"message": "hi", "correlationId": "c"});
        for _ in 0..2 {
            let call = EntityCall::new(entity.clone(), "run", Some(request.clone()));
            let (agent, ending) = (agent.clone(), call.ending.clone());
            let work = tokio::spawn(async move { agent.call(call).await.is_err() });
            in_time(started.notified()).await;
            tokio::time::sleep(Duration::from_millis(5)).await;
            // The turn gives itself back, and the same request comes again.
            ending.stop("the worker ends");
            assert!(in_time(work).await.unwrap());
        }
        let page = live
            .read(&TurnKey::new(entity.to_string(), "c"), None)
            .await;
        let page = page.unwrap();
        let starts = page
            .iter()
            .filter(|(_, event)| matches!(event.kind, LiveKind::Started));
        let starts: Vec<u64> = starts.map(|(_, event)| event.order).collect();
        assert!(starts.len() == 2 && starts[0] < starts[1], "{starts:?}");
    }
}
