//! Keeps the agent and the reader of a stream together.
//!
//! The SDK has room for 32 events. A reader that is further behind gets an error in place of the rest of the answer, for example a person
//! with a slow connection. So a task of its own takes the events at once and keeps them for the reader, and the agent gives the next
//! event only when that task is close behind.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::stream;
use tokio::sync::{Semaphore, mpsc};
use tracing::Instrument as _;
use uuid::Uuid;

use super::handler::Events;

/// How many events the agent may be in front.
const AHEAD: usize = 16;
/// The agent goes on without the reader after this time. It only counts when the SDK lost an event.
const PATIENCE: Duration = Duration::from_secs(5);

/// The streams that begin now. The executor finds the one of its run by name.
#[derive(Clone, Default)]
pub(super) struct Paces(Arc<Mutex<HashMap<String, Arc<Semaphore>>>>);

/// The side of the reader. The agent is free when it goes away.
pub(super) struct Reader {
    pub name: String,
    room: Arc<Semaphore>,
    paces: Paces,
}

impl Paces {
    fn all(&self) -> MutexGuard<'_, HashMap<String, Arc<Semaphore>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new stream.
    pub(super) fn begin(&self) -> Reader {
        let name = Uuid::new_v4().to_string();
        let room = Arc::new(Semaphore::new(AHEAD));
        self.all().insert(name.clone(), Arc::clone(&room));
        Reader {
            name,
            room,
            paces: self.clone(),
        }
    }

    /// The events of a run, not faster than its reader. Without a reader they come as they are.
    pub(super) fn hold(&self, events: Events, name: Option<&str>) -> Events {
        let Some(room) = name.and_then(|name| self.all().get(name).cloned()) else {
            return events;
        };
        let paced = events.then(move |event| {
            let room = Arc::clone(&room);
            async move {
                match tokio::time::timeout(PATIENCE, room.acquire()).await {
                    Ok(Ok(place)) => place.forget(),
                    // The reader is gone.
                    Ok(Err(_)) => {}
                    Err(_) => room.close(),
                }
                event
            }
        });
        paced.boxed()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.paces.all().remove(&self.name);
        self.room.close();
    }
}

/// Takes the events at once and keeps them until somebody reads them. `kept` lives as long as the events come.
///
/// The events that wait here are a part of the answer, and the task has the whole answer too.
pub(super) fn read_ahead<T: Send + 'static>(
    mut events: Events,
    reader: Option<Reader>,
    kept: T,
) -> Events {
    let (out, waiting) = mpsc::unbounded_channel();
    let work = async move {
        let _kept = kept;
        loop {
            let event = tokio::select! {
                event = events.next() => event,
                () = out.closed() => None,
            };
            let Some(event) = event else { break };
            if let Some(reader) = &reader {
                reader.room.add_permits(1);
            }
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
