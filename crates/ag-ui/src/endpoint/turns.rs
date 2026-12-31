//! One run at a time for each conversation.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::Emitter;
use agent_framework_core::types::Result;
use agent_framework_hosting::Turns;
use futures_util::StreamExt as _;
use tokio::time::timeout;

use super::{BUSY, EventSource};
use crate::ids::new_id;
use crate::protocol::{Event, EventKind, RunInput};
use crate::run::{EventStream, RunContext};
use crate::snapshots::run_started;

/// So long a request waits for the run before it. The reader of that run can have stopped to read, and its connection can look good
/// for hours.
const PATIENCE: Duration = Duration::from_mins(1);

/// A scope and a thread.
type Key = (Option<String>, String);

/// The runs that live as long as their reader. The next request of the same thread waits until the one before it is over: both would
/// read the same stored conversation, and the later one would write over the other.
#[derive(Default)]
pub(super) struct DirectRuns(Arc<Turns<Key>>);

impl DirectRuns {
    /// Runs the source when it is the turn of this thread. The turn ends with the run, also when the reader goes away before the end.
    /// A request without a thread gets a new one, so it waits for nobody.
    pub(super) fn run(
        &self,
        source: Arc<dyn EventSource>,
        input: RunInput,
        context: RunContext,
    ) -> EventStream {
        let Some(thread) = input.thread_id.clone().filter(|id| !id.is_empty()) else {
            return source.run(input, context);
        };
        let turns = Arc::clone(&self.0);
        let key = (context.scope.clone(), thread);
        EventStream::generate(move |out| async move {
            let Ok(turn) = timeout(PATIENCE, turns.wait(&key)).await else {
                refuse(&out, input, &key.1).await;
                return Ok(());
            };
            let mut events = source.run(input, context);
            // The last event waits until the thread is free. A client that answers it at once must not wait for itself.
            let mut last = Vec::new();
            while let Some(event) = events.next().await {
                let event = event?;
                if event.is_run_end() || !last.is_empty() {
                    last.push(event);
                } else {
                    out.send(event).await;
                }
            }
            drop(events);
            drop(turn);
            send_all(&out, last).await
        })
    }
}

async fn send_all(out: &Emitter<Event>, events: Vec<Event>) -> Result<()> {
    for event in events {
        out.send(event).await;
    }
    Ok(())
}

async fn refuse(out: &Emitter<Event>, input: RunInput, thread: &str) {
    tracing::warn!("an AG-UI request waited too long for the run before it in the same thread");
    let run_id = input.run_id.filter(|id| !id.is_empty());
    let run_id = run_id.unwrap_or_else(new_id);
    out.send(run_started(&run_id, thread)).await;
    let error = EventKind::RunError {
        message: BUSY.to_owned(),
        code: Some("THREAD_BUSY".to_owned()),
    };
    out.send(error.into()).await;
}
