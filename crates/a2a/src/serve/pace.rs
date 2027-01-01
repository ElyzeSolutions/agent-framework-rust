//! Keeps the agent and the readers of its events together.
//!
//! The SDK has room for 32 events. A reader that is further behind gets an error in place of the rest of the answer: a person with a
//! slow connection, but also the SDK itself when an answer has many messages. So a task of its own takes the events of a stream at once
//! and keeps them for the person, and the agent gives the next event only when each reader is close behind.
//!
//! What it keeps has a limit in bytes. A reader that is so far behind holds the agent for a short time. When it still reads nothing, its
//! stream ends with an error, and the agent and all other readers go on.

use std::collections::HashMap;
use std::future::poll_fn;
use std::io;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use a2a::{A2AError, StreamResponse};
use futures_util::StreamExt as _;
use futures_util::stream;
use tokio::sync::{Semaphore, mpsc};
use tokio::time::timeout;
use tracing::Instrument as _;

use super::handler::Events;

/// How many events the agent may be in front.
const AHEAD: usize = 8;

/// How many bytes of events may wait for one reader.
pub(super) const WAITING_BYTES: u32 = 8 * 1024 * 1024;
/// A semaphore has room for this number on each machine.
pub(super) const MOST_WAITING_BYTES: u32 = 256 * 1024 * 1024;

/// How long the agent waits for a reader with too many events.
const PATIENCE: Duration = Duration::from_secs(5);

const TOO_SLOW: &str = "The reader of this stream is too slow, so the stream ends here. The task goes on: get the task, or \
                        subscribe to it again.";

type Rooms = HashMap<String, Vec<Arc<Semaphore>>>;

/// The readers of now. Each waits for a task, or for the run of a request whose task has no id yet.
#[derive(Clone, Default)]
pub(super) struct Paces(Arc<Mutex<Rooms>>);

/// The side of a reader. The agent is free when it goes away.
pub(super) struct Reader {
    name: String,
    room: Arc<Semaphore>,
    paces: Paces,
}

impl Paces {
    fn all(&self) -> MutexGuard<'_, Rooms> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a reader of a task or of a run.
    pub(super) fn join(&self, name: String) -> Reader {
        let room = Arc::new(Semaphore::new(AHEAD));
        let mut all = self.all();
        all.entry(name.clone()).or_default().push(Arc::clone(&room));
        drop(all);
        Reader {
            name,
            room,
            paces: self.clone(),
        }
    }

    /// The events of a run, not faster than the readers with one of these names.
    pub(super) fn hold(&self, events: Events, names: Vec<String>) -> Events {
        let paces = self.clone();
        let paced = events.then(move |event| {
            let all = paces.all();
            let rooms = names.iter().filter_map(|name| all.get(name)).flatten();
            let rooms: Vec<_> = rooms.cloned().collect();
            drop(all);
            async move {
                for room in rooms {
                    // The room is closed when the reader is gone.
                    if let Ok(place) = room.acquire().await {
                        place.forget();
                    }
                }
                event
            }
        });
        paced.boxed()
    }
}

impl Reader {
    /// Waits for something that reads the events inside. When it has to wait, it has taken all events that are there.
    pub(super) async fn follow<F: Future>(&self, work: F) -> F::Output {
        let mut work = pin!(work);
        poll_fn(|context| {
            let polled = work.as_mut().poll(context);
            if polled.is_pending() {
                let used = AHEAD.saturating_sub(self.room.available_permits());
                self.room.add_permits(used);
            }
            polled
        })
        .await
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let mut all = self.paces.all();
        if let Some(rooms) = all.get_mut(&self.name) {
            rooms.retain(|room| !Arc::ptr_eq(room, &self.room));
            if rooms.is_empty() {
                all.remove(&self.name);
            }
        }
        drop(all);
        self.room.close();
    }
}

/// Takes the events at once and keeps them until somebody reads them. `kept` lives as long as the events come.
///
/// The events that wait here are a part of the answer, and the task has the whole answer too. Not more than `limit` bytes wait, or one
/// event when it is bigger.
pub(super) fn read_ahead<T: Send + 'static>(
    mut events: Events,
    reader: Reader,
    kept: T,
    limit: u32,
) -> Events {
    // The permits are the limit of this queue: each event has one for each of its bytes until the reader takes it.
    let (out, waiting) = mpsc::unbounded_channel();
    let room = Arc::new(Semaphore::new(limit as usize));
    let work = async move {
        let _kept = kept;
        loop {
            let event = tokio::select! {
                event = reader.follow(events.next()) => event,
                () = out.closed() => None,
            };
            let Some(event) = event else { break };
            let size = size_of(&event).min(limit);
            // A reader that goes away gives all permits back.
            let place = Arc::clone(&room).acquire_many_owned(size);
            let Ok(place) = timeout(PATIENCE, place).await else {
                tracing::warn!("the stream of a task ends early, because its reader is too slow");
                let _ = out.send((Err(A2AError::internal(TOO_SLOW)), None));
                break;
            };
            if out.send((event, place.ok())).is_err() {
                break;
            }
        }
    };
    tokio::spawn(work.in_current_span());
    stream::unfold(waiting, |mut waiting| async move {
        let (event, _place) = waiting.recv().await?;
        Some((event, waiting))
    })
    .boxed()
}

/// The size of an event as JSON.
fn size_of(event: &Result<StreamResponse, A2AError>) -> u32 {
    u32::try_from(event.as_ref().map_or(0, json_bytes)).unwrap_or(u32::MAX)
}

/// The size of a value as JSON. That is about its size in the memory.
pub(super) fn json_bytes<T: serde::Serialize>(value: &T) -> usize {
    struct Count(usize);

    impl io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut count = Count(0);
    // A value that has no JSON form cannot go out either.
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}
