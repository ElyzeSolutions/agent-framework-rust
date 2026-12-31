//! The events of a task, and the news about them.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_a2a::TaskPlace;
use agent_framework_a2a::protocol::{A2AError, Part, StreamResponse, Task, TaskState};
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::OpenTurn;
use agent_framework_hosting::{Outlet, Work};
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};

use crate::runs::{Run, RunGuard};
use crate::snapshots::Snapshot;

pub(crate) type Event = Result<StreamResponse, A2AError>;

/// The side of the work.
pub(crate) struct Events {
    pub(crate) place: TaskPlace,
    pub(crate) run: Arc<Run>,
    out: Outlet<Event>,
    sent: AtomicUsize,
}

impl Events {
    pub(crate) fn new(place: TaskPlace, run: Arc<Run>, out: Outlet<Event>) -> Self {
        Self {
            place,
            run,
            out,
            sent: AtomicUsize::new(0),
        }
    }

    pub(crate) async fn send(&self, event: Event) {
        self.sent.fetch_add(1, Ordering::Relaxed);
        self.out.send(event).await;
    }

    pub(crate) async fn status(&self, state: TaskState, parts: Vec<Part>) {
        let message = (!parts.is_empty()).then(|| self.place.message(parts, &JsonMap::default()));
        self.send(Ok(self.place.status(state, message))).await;
    }

    pub(crate) async fn artifact(&self, snapshot: Option<Snapshot>) {
        if let Some(Snapshot { artifact, is_last }) = snapshot {
            self.send(Ok(self.place.artifact(artifact, false, is_last)))
                .await;
        }
    }

    /// Asks again what the task asked, and says why this message did not count.
    pub(crate) async fn ask_again(&self, task: &Task, notice: String) {
        let asked = task.status.message.iter().flat_map(|asked| &asked.parts);
        let mut parts = vec![Part::text(notice)];
        parts.extend(asked.filter(|part| part.as_text().is_none()).cloned());
        self.status(task.status.state.clone(), parts).await;
    }

    /// Waits until the store has all events so far. The run also ends here when the store refused one.
    pub(crate) async fn saved(&self) {
        self.run
            .until_saved(self.sent.load(Ordering::Relaxed))
            .await;
    }
}

/// The side of the server. It asks for an event only when the one before is in the store, so this is where the run learns it.
///
/// `open` is the count for the end of the process: it goes on until the last event is in the store.
pub(crate) fn events(
    work: Work<Event>,
    guard: RunGuard,
    open: OpenTurn,
) -> BoxStream<'static, Event> {
    let state = (work, 0, guard, open);
    stream::unfold(state, |(mut work, given, guard, open)| async move {
        guard.saved(given);
        let event = match work.next().await? {
            Ok(event) => event,
            Err(error) => {
                tracing::error!(error = %log_text(&error), "the work on a task stopped in the middle");
                Err(A2AError::internal(crate::FAILED))
            }
        };
        Some((event, (work, given + 1, guard, open)))
    })
    .boxed()
}
