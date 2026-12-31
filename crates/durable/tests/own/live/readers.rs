//! Who reads the live text, and what goes wrong on the way.

use agent_framework_core::AgentExt;
use agent_framework_core::types::{AgentResponseUpdate, Error, ErrorKind};
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::worker::{EntityCall, EntityHandler};

use super::*;

#[tokio::test]
async fn a_reader_sees_the_parts_and_can_come_back() {
    let model = FakeClient::new([parts(&["one ", "two ", "three"])]);
    let room = Room::open(Arc::new(MemoryLive::new()), &model, Vec::new());
    let handle = room.start("t").await;
    let mut updates = Box::pin(handle.updates(None));
    let mut cursor = None;
    while let Some(one) = in_time(updates.next()).await {
        let one = one.unwrap();
        if word(&one.kind) == "one " {
            cursor = Some(one.cursor);
            break;
        }
    }
    drop(updates);
    assert_eq!(seen(&handle, cursor).await, ["two ", "three", "<end>"]);
    // A reader that comes after the end gets all of it.
    let all = ["<start>", "one ", "two ", "three", "<end>"];
    assert_eq!(seen(&handle, None).await, all);
    let answer = in_time(handle.answer()).await;
    assert_eq!(answer.response.text(), "one two three");
}

/// The agent of the caller is an agent as each other one: its stream has the parts while the model writes them.
#[tokio::test]
async fn the_stream_of_a_remote_agent_is_live() {
    let model = FakeClient::new([parts(&["one ", "two"]), parts(&["whole"])]);
    let room = Room::open(Arc::new(MemoryLive::new()), &model, Vec::new());
    let agent = room.agent();
    let mut stream = agent.run("hi").stream();
    let mut texts = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        texts.push(update.unwrap().text());
    }
    assert_eq!(texts, ["one ", "two"]);
    let answer = in_time(stream.finish()).await.unwrap();
    assert_eq!(answer.text(), "one two");
    let answer = in_time(agent.run("hi")).await.unwrap();
    assert_eq!(answer.text(), "whole");
}

/// A turn that starts again writes its text again. Nobody may see the two texts as one.
#[tokio::test]
async fn an_event_of_an_older_run_does_not_reach_the_reader() {
    let model = FakeClient::new([parts(&["unused"])]);
    let live = Arc::new(MemoryLive::new());
    let room = Room::open(Arc::clone(&live) as _, &model, Vec::new());
    let address = room.agent().create_session().address().unwrap().unwrap();
    let handle = room.agent().handle(address, "t").unwrap();
    let key = TurnKey::new(handle.address().entity().unwrap().to_string(), "t");
    let text = |run: &str, text: &str| {
        let update = AgentResponseUpdate::text_part(text);
        LiveEvent::new(run, LiveKind::Update(Box::new(update)))
    };
    let events = vec![
        LiveEvent::new("1", LiveKind::Started),
        text("1", "old "),
        LiveEvent::new("2", LiveKind::Started),
        text("2", "new"),
        text("1", "late"),
        LiveEvent::new("1", LiveKind::Ended),
        LiveEvent::new("2", LiveKind::Ended),
    ];
    live.push(&key, events).await.unwrap();
    let all = ["<start>", "old ", "<start>", "new", "<end>"];
    assert_eq!(seen(&handle, None).await, all);
}

/// The reader comes back, and the first new event is one of a worker that lost the turn.
#[tokio::test]
async fn a_reader_that_comes_back_stays_with_its_run() {
    let model = FakeClient::new([parts(&["unused"])]);
    let live = Arc::new(MemoryLive::new());
    let room = Room::open(Arc::clone(&live) as _, &model, Vec::new());
    let address = room.agent().create_session().address().unwrap().unwrap();
    let handle = room.agent().handle(address, "t").unwrap();
    let key = TurnKey::new(handle.address().entity().unwrap().to_string(), "t");
    let start = |run: &str| LiveEvent::new(run, LiveKind::Started);
    live.push(&key, vec![start("1"), start("2")]).await.unwrap();
    let cursor = {
        let mut updates = Box::pin(handle.updates(None));
        in_time(updates.next()).await.unwrap().unwrap();
        in_time(updates.next()).await.unwrap().unwrap().cursor
    };
    let update = AgentResponseUpdate::text_part("late");
    let events = vec![
        LiveEvent::new("1", LiveKind::Update(Box::new(update))),
        LiveEvent::new("2", LiveKind::Ended),
    ];
    live.push(&key, events).await.unwrap();
    assert_eq!(seen(&handle, Some(cursor)).await, ["<end>"]);
}

/// How a channel is broken.
#[derive(Clone, Copy, PartialEq)]
enum Trouble {
    Refuses,
    Hangs,
}

struct Broken(Trouble);

impl Broken {
    fn end<T: Send + 'static>(&self) -> BoxFuture<'static, Result<T>> {
        match self.0 {
            Trouble::Refuses => {
                let error = Error::new(ErrorKind::Storage, "private");
                Box::pin(std::future::ready(Err(error)))
            }
            Trouble::Hangs => Box::pin(std::future::pending()),
        }
    }
}

impl LiveChannel for Broken {
    fn push<'a>(&'a self, _: &'a TurnKey, _: Vec<LiveEvent>) -> BoxFuture<'a, Result<()>> {
        self.end()
    }
    fn read<'a>(&'a self, _: &'a TurnKey, _: Option<&'a str>) -> BoxFuture<'a, Result<LivePage>> {
        self.end()
    }
    fn stop<'a>(&'a self, _: &'a TurnKey) -> BoxFuture<'a, Result<()>> {
        self.end()
    }
    fn is_stopped<'a>(&'a self, _: &'a TurnKey) -> BoxFuture<'a, Result<bool>> {
        self.end()
    }
}

/// The live text decides nothing. Without it, the caller still gets its answer.
#[tokio::test(start_paused = true)]
async fn a_broken_channel_does_not_change_the_answer() {
    for trouble in [Trouble::Refuses, Trouble::Hangs] {
        let texts: Vec<String> = (0..600).map(|number| format!("{number} ")).collect();
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let model = FakeClient::new([parts(&texts)]);
        let agent = ChatAgent::builder(model).name("poet").build().unwrap();
        let live: Arc<dyn LiveChannel> = Arc::new(Broken(trouble));
        let agent = DurableAgent::new(Arc::new(agent)).unwrap().with_live(live);
        let entity = EntityId::new("dafx-poet", "s").unwrap();
        let request = json!({"message": "hi", "correlationId": "c"});
        let call = EntityCall::new(entity, "run", Some(request));
        let start = tokio::time::Instant::now();
        let reply = agent.call(call).await;
        assert!(reply.is_ok());
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{:?}",
            start.elapsed()
        );
    }
}

#[tokio::test]
async fn a_reader_of_a_broken_channel_gets_the_answer_as_a_whole() {
    let model = FakeClient::new([parts(&["one ", "two"])]);
    let live: Arc<dyn LiveChannel> = Arc::new(Broken(Trouble::Refuses));
    let room = Room::open(live, &model, Vec::new());
    let mut stream = room.agent().run("hi").stream();
    let mut text = String::new();
    while let Some(update) = in_time(stream.next()).await {
        text += &update.unwrap().text();
    }
    assert_eq!(text, "one two");
}

/// The worker has no channel, so no event ever comes.
#[tokio::test]
async fn a_reader_does_not_wait_for_ever() {
    let model = FakeClient::new([parts(&["one ", "two"])]);
    let mut room = Room::open(Arc::new(MemoryLive::new()), &model, Vec::new());
    room.live = Arc::new(MemoryLive::new());
    let handle = room.start("t").await;
    assert_eq!(seen(&handle, None).await, [""; 0]);
}
