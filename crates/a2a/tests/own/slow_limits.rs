//! A reader that holds a stream and reads nothing. The clock of these tests is not the real one, so nobody waits.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::server::{RequestHandler as _, ServiceParams};
use agent_framework_a2a::{A2AExecutor, A2AServer, A2AServerBuilder, MemoryTaskStore};
use agent_framework_testkit::{Act, ActingAgent, text_updates};
use futures_util::StreamExt as _;
use futures_util::stream::BoxStream;
use tokio::sync::Semaphore;

use crate::remote::in_time;
use crate::slow::{ended, hello};

type Events = BoxStream<'static, Result<StreamResponse, A2AError>>;

/// The parts have 16 MiB together. That is two times the limit for one reader.
const PARTS: usize = 64;
const BYTES: usize = 256 * 1024;
const LIMIT: usize = 8 * 1024 * 1024;

/// An agent that waits for its readers, and then gives everything at once.
struct Big {
    agent: ActingAgent,
    go: Arc<Semaphore>,
}

impl Big {
    fn new() -> Self {
        let text = "x".repeat(BYTES);
        let parts = Act::Stream(text_updates("m", &[&*text; PARTS]));
        let go = Arc::new(Semaphore::new(0));
        let agent = ActingAgent::new(Act::Gate(Vec::new(), Arc::clone(&go), Box::new(parts)));
        Self { agent, go }
    }

    fn server(&self) -> A2AServerBuilder {
        A2AServer::builder(A2AExecutor::builder(self.agent.clone()).build().unwrap())
    }

    fn go(&self) {
        self.go.add_permits(1);
    }
}

async fn start(server: &A2AServer) -> (String, Events) {
    let headers = ServiceParams::new();
    let stream = server.send_streaming_message(&headers, hello());
    let mut stream = in_time(stream).await.unwrap();
    let first = in_time(stream.next()).await.unwrap().unwrap();
    let StreamResponse::Task(task) = first else {
        panic!("a stream begins with the task");
    };
    (task.id, stream)
}

async fn subscribe(server: &A2AServer, id: &str) -> Events {
    let request = SubscribeToTaskRequest {
        id: id.to_owned(),
        tenant: None,
    };
    let headers = ServiceParams::new();
    let stream = server.subscribe_to_task(&headers, request);
    in_time(stream).await.unwrap()
}

/// Everything that waited for a reader: the bytes of the results, and the error at the end.
async fn left(mut stream: Events) -> (usize, Option<String>) {
    let mut bytes = 0;
    while let Some(event) = in_time(stream.next()).await {
        match event {
            Ok(StreamResponse::ArtifactUpdate(event)) => {
                let texts = event
                    .artifact
                    .parts
                    .iter()
                    .filter_map(|part| part.as_text());
                bytes += texts.map(str::len).sum::<usize>();
            }
            Ok(_) => {}
            Err(error) => {
                assert!(in_time(stream.next()).await.is_none());
                return (bytes, Some(error.message));
            }
        }
    }
    (bytes, None)
}

#[tokio::test(start_paused = true)]
async fn what_waits_for_a_reader_has_a_limit() {
    let agent = Big::new();
    let server = agent.server().build();
    let (id, first) = start(&server).await;
    let second = subscribe(&server, &id).await;
    agent.go();
    // They read nothing for a long time, and the agent comes to its end without them.
    tokio::time::sleep(Duration::from_secs(60)).await;
    let task = ended(&server, &id).await;
    assert_eq!(task.status.state, TaskState::Completed);
    assert_eq!(task.artifacts.unwrap()[0].parts.len(), PARTS);
    for stream in [first, second] {
        let (bytes, error) = left(stream).await;
        assert!(bytes <= LIMIT, "{bytes}");
        // The caller learns that something is missing and where it is.
        let error = error.expect("an end with a reason");
        assert!(
            error.contains("too slow") && error.contains("get the task"),
            "{error}"
        );
    }
}

/// The others wait only a short time, and one time.
#[tokio::test(start_paused = true)]
async fn a_reader_beside_it_gets_everything() {
    let agent = Big::new();
    let server = agent.server().build();
    let (id, _holds) = start(&server).await;
    let reads = subscribe(&server, &id).await;
    agent.go();
    let begun = tokio::time::Instant::now();
    let (_, error) = left(reads).await;
    assert_eq!(error, None);
    assert!(begun.elapsed() < Duration::from_secs(10));
}

/// A short break, for example of a phone, costs nothing.
#[tokio::test(start_paused = true)]
async fn a_reader_that_goes_on_in_time_loses_nothing() {
    let agent = Big::new();
    let server = agent.server().build();
    let (_, stream) = start(&server).await;
    agent.go();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(left(stream).await, (PARTS * BYTES, None));
}

/// Each event is bigger than the limit. Then they come one after the other.
#[tokio::test(start_paused = true)]
async fn one_event_can_be_bigger_than_the_limit() {
    let agent = Big::new();
    let limit = NonZeroU32::new(1024).unwrap();
    let server = agent.server().waiting_bytes(limit).build();
    let (_, stream) = start(&server).await;
    agent.go();
    assert_eq!(left(stream).await, (PARTS * BYTES, None));
}

/// A reader leaves with a full queue. Nothing stays behind: the background work has the store, and lets it go.
#[tokio::test(start_paused = true)]
async fn a_reader_that_leaves_gives_everything_back() {
    let store = Arc::new(MemoryTaskStore::new());
    let kept = Arc::downgrade(&store);
    let agent = Big::new();
    let server = agent.server().task_store(store).build();
    let (id, first) = start(&server).await;
    let second = subscribe(&server, &id).await;
    agent.go();
    tokio::time::sleep(Duration::from_secs(1)).await;
    drop((first, second));
    ended(&server, &id).await;
    drop(server);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(kept.strong_count(), 0);
}
