//! A second worker does the turn again, and the events of both come to one reader.

use super::*;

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
    desk.finish().await;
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
}

/// The first worker lost the turn and is slow. Its start comes after the one of the second worker.
#[tokio::test]
async fn a_late_start_of_an_older_run_does_not_take_the_reader_back() {
    let desk = Desk::open(100);
    desk.finish().await;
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

/// The worker sends the end before the scheduler has the state, and it can die in between. Who hears of the end must find the answer.
#[tokio::test]
async fn the_end_comes_when_the_answer_is_saved() {
    let desk = Desk::open(100);
    let first = vec![LiveKind::Started, text("one"), LiveKind::Ended];
    desk.push(events(1, first)).await;
    let mut updates = Box::pin(desk.handle.updates(None));
    let mut next = async || word(&in_time(updates.next()).await.unwrap().unwrap().kind);
    assert_eq!([next().await, next().await], ["<start>", "one"]);
    let end = tokio::time::timeout(Duration::from_millis(250), next()).await;
    assert!(end.is_err(), "{end:?}");
    // Another worker does the turn again, so the first end was none.
    desk.push(events(2, vec![LiveKind::Started, text("two")]))
        .await;
    assert_eq!([next().await, next().await], ["<start>", "two"]);
    desk.push(events(2, vec![LiveKind::Ended])).await;
    desk.finish().await;
    assert_eq!(next().await, "<end>");
    assert!(desk.handle.look().await.unwrap().is_some());
    assert!(in_time(updates.next()).await.is_none());
}

/// A store that gives the events of one run at a time.
struct Pages(MemoryLive);

impl LiveChannel for Pages {
    fn push<'a>(&'a self, turn: &'a TurnKey, events: Vec<LiveEvent>) -> BoxFuture<'a, Result<()>> {
        self.0.push(turn, events)
    }

    fn read<'a>(
        &'a self,
        turn: &'a TurnKey,
        after: Option<&'a str>,
    ) -> BoxFuture<'a, Result<LivePage>> {
        Box::pin(async move {
            let mut page = self.0.read(turn, after).await?;
            let end = page
                .iter()
                .position(|(_, event)| matches!(event.kind, LiveKind::Ended));
            page.truncate(end.map_or(page.len(), |end| end + 1));
            Ok(page)
        })
    }

    fn stop<'a>(&'a self, turn: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        self.0.stop(turn)
    }

    fn is_stopped<'a>(&'a self, turn: &'a TurnKey) -> BoxFuture<'a, Result<bool>> {
        self.0.is_stopped(turn)
    }
}

/// The first worker wrote its end, and its delivery got lost. The answer of the second one is saved before somebody reads.
#[tokio::test]
async fn the_end_of_a_run_whose_answer_was_not_saved_is_no_end() {
    use agent_framework_durable::worker::{EntityCall, EntityHandler as _};

    let live: Arc<dyn LiveChannel> = Arc::new(Pages(MemoryLive::new()));
    let model = FakeClient::new([parts(&["the ", "saved one"])]);
    let room = Room::open(Arc::clone(&live), &model, Vec::new());
    let session = room.agent().create_session();
    let entity = session.address().unwrap().unwrap().entity().unwrap();

    let lost = ChatAgent::builder(FakeClient::new([parts(&["lost"])])).name("poet");
    let lost = DurableAgent::new(Arc::new(lost.build().unwrap())).unwrap();
    let request = json!({"message": "hi", "correlationId": "t"});
    let call = EntityCall::new(entity, "run", Some(request));
    let _ = in_time(lost.with_live(live).call(call)).await.unwrap();
    // Without notes the clock says which run is the later one.
    tokio::time::sleep(Duration::from_millis(5)).await;

    let request = DurableRunRequest::new("hi", "t").unwrap();
    let turn = room.agent().start(&request, Some(&session)).await.unwrap();
    let answer = in_time(turn.answer()).await;
    assert_eq!(answer.response.text(), "the saved one");
    let all = ["<start>", "lost", "<start>", "the ", "saved one", "<end>"];
    assert_eq!(seen(&turn, None).await, all);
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
