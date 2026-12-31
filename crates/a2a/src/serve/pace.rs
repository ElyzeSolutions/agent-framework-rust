//! Keeps the agent and the readers of its events together.
//!
//! The SDK has room for 32 events. A reader that is further behind gets an error in place of the rest of the answer: a person with a
//! slow connection, but also the SDK itself when an answer has many messages. So a task of its own takes the events of a stream at once
//! and keeps them for the person, and the agent gives the next event only when each reader is close behind.

use std::collections::HashMap;
use std::future::poll_fn;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures_util::StreamExt as _;
use futures_util::stream;
use tokio::sync::{Semaphore, mpsc};
use tracing::Instrument as _;

use super::handler::Events;

/// How many events the agent may be in front.
const AHEAD: usize = 8;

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
/// The events that wait here are a part of the answer, and the task has the whole answer too.
pub(super) fn read_ahead<T: Send + 'static>(mut events: Events, reader: Reader, kept: T) -> Events {
    let (out, waiting) = mpsc::unbounded_channel();
    let work = async move {
        let _kept = kept;
        loop {
            let event = tokio::select! {
                event = reader.follow(events.next()) => event,
                () = out.closed() => None,
            };
            let Some(event) = event else { break };
            if out.send(event).is_err() {
                break;
            }
        }
    };
    tokio::spawn(work.in_current_span());
    stream::unfold(waiting, |mut waiting| async move {
        let event = waiting.recv().await?;
        Some((event, waiting))
    })
    .boxed()
}
