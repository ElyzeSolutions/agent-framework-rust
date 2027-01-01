//! Looks at a run until its end.

use std::collections::HashSet;
use std::time::Duration;

use agent_framework_core::types::{Error, Result};
use agent_framework_workflows::{DataValue, EventOrigin, RequestInfo, WorkflowEvent};
use futures_util::{Stream, TryStreamExt as _};
use serde::Serialize;

use super::client::{WorkflowClient, ended, shown};
use super::progress::{RoundEvent, Shown};
use super::wire;
use crate::backend::{OrchestrationInfo, RunPhase};

/// Something new in a run.
#[derive(Debug)]
#[non_exhaustive]
pub enum RunNews {
    /// An event. A request comes as [`Request`](Self::Request) and not as an event.
    Event(RoundEvent),
    /// The run or a workflow inside of it asks. Give it to [`WorkflowHandle::answer`].
    Request(RequestInfo),
    /// The run ended with these outputs. Nothing comes after it.
    Completed(Vec<DataValue>),
    /// The run ended without outputs, and this is the reason. Nothing comes after it.
    Failed(Error),
}

/// One run of a durable workflow. The run goes on when you drop it.
///
/// It does not know who asks: your program checks the right of a person to the run, as for [`WorkflowClient`].
#[derive(Debug, Clone)]
pub struct WorkflowHandle {
    client: WorkflowClient,
    id: String,
}

impl WorkflowHandle {
    pub(super) const fn new(client: WorkflowClient, id: String) -> Self {
        Self { client, id }
    }

    /// The instance id. With it, [`WorkflowClient::attach`] finds the run again.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The name of the workflow.
    #[must_use]
    pub fn workflow(&self) -> &str {
        self.client.workflow()
    }

    /// How far the run is. `None`: the workflow has no such run.
    ///
    /// # Errors
    ///
    /// The scheduler did not answer.
    pub async fn phase(&self) -> Result<Option<RunPhase>> {
        self.client.phase(&self.id).await
    }

    /// Waits for the end of the run and gives its outputs, see [`WorkflowClient::outputs`].
    ///
    /// # Errors
    ///
    /// As for [`WorkflowClient::outputs`].
    pub async fn outputs(&self) -> Result<Vec<DataValue>> {
        self.client.outputs(&self.id).await
    }

    /// Gives the events of the run, each open request one time, and at last its end.
    ///
    /// It looks at the status as [`WorkflowClient::stream`] does, so the same is true for late and lost events. An error of the stream
    /// says that the client could not look: the run can still go on, and you can watch it again.
    pub fn watch(&self) -> impl Stream<Item = Result<RunNews>> + Send + 'static {
        let reader = Reader::new(self.client.clone(), self.id.clone());
        let news = futures_util::stream::try_unfold(
            (reader, HashSet::new()),
            async |(mut reader, mut asked): (Reader, HashSet<String>)| {
                let Some((state, events)) = reader.next().await? else {
                    return Ok::<_, Error>(None);
                };
                let is_event =
                    |event: &RoundEvent| !matches!(event.event, WorkflowEvent::Request(_));
                let events = events.into_iter().filter(is_event);
                let mut news: Vec<_> = events.map(RunNews::Event).collect();
                let end = end(&state);
                let open = reader.client.open(state).await?;
                // A status without room can hide a request for a time. It is still the same one when it comes back.
                let open = open.into_iter();
                let open = open.filter(|request| asked.insert(request.request_id.clone()));
                news.extend(open.map(RunNews::Request));
                news.extend(end);
                Ok(Some((news, (reader, asked))))
            },
        );
        flat(news)
    }

    /// Answers a request of [`watch`](Self::watch) or of [`WorkflowClient::requests`].
    ///
    /// # Errors
    ///
    /// As for [`WorkflowClient::answer`].
    pub async fn answer(&self, request: &RequestInfo, answer: impl Serialize) -> Result<()> {
        let request = &request.request_id;
        self.client.answer(&self.id, request, answer).await
    }

    /// Ends the run and the workflows inside of it.
    ///
    /// # Errors
    ///
    /// As for [`WorkflowClient::terminate`].
    pub async fn terminate(&self) -> Result<()> {
        self.client.terminate(&self.id).await
    }
}

/// The last news of a run that is at its end.
fn end(state: &OrchestrationInfo) -> Option<RunNews> {
    match state.phase {
        RunPhase::Completed => Some(match wire::outputs(state.output.clone()) {
            Ok(outputs) => RunNews::Completed(outputs),
            Err(error) => RunNews::Failed(error),
        }),
        phase if phase.is_final() => Some(RunNews::Failed(ended(state))),
        _ => None,
    }
}

/// The events of a run.
pub(super) fn events(
    client: WorkflowClient,
    id: String,
) -> impl Stream<Item = Result<RoundEvent>> + Send + 'static {
    let reader = Reader::new(client, id);
    flat(futures_util::stream::try_unfold(
        reader,
        async |mut reader: Reader| {
            let next = reader.next().await?;
            Ok(next.map(|(_, events)| (events, reader)))
        },
    ))
}

fn flat<T: Send + 'static>(
    parts: impl Stream<Item = Result<Vec<T>>> + Send + 'static,
) -> impl Stream<Item = Result<T>> + Send + 'static {
    parts
        .map_ok(|part| futures_util::stream::iter(part.into_iter().map(Ok)))
        .try_flatten()
}

/// Looks at the status again and again.
struct Reader {
    client: WorkflowClient,
    id: String,
    /// How many events of the run this reader knows.
    seen: usize,
    is_over: bool,
    pause: Duration,
}

impl Reader {
    const fn new(client: WorkflowClient, id: String) -> Self {
        Self {
            client,
            id,
            seen: 0,
            is_over: false,
            pause: Duration::ZERO,
        }
    }

    /// The next state with its new events. `None` comes after the last state.
    async fn next(&mut self) -> Result<Option<(OrchestrationInfo, Vec<RoundEvent>)>> {
        if self.is_over {
            return Ok(None);
        }
        tokio::time::sleep(self.pause).await;
        let state = self.client.known(&self.id).await?;
        self.is_over = state.phase.is_final();
        let events = self.fresh(shown(&state));
        let polling = self.client.polling;
        self.pause = if events.is_empty() {
            let longer = self.pause.saturating_mul(2);
            longer.clamp(polling.first, polling.longest)
        } else {
            polling.first
        };
        Ok(Some((state, events)))
    }

    fn fresh(&mut self, shown: Shown) -> Vec<RoundEvent> {
        let events = shown.events.unwrap_or_default();
        let lost = shown.events_dropped.saturating_sub(self.seen);
        let warning = (lost > 0).then(|| RoundEvent {
            iteration: events.first().map_or(0, |event| event.iteration),
            event: WorkflowEvent::Warning {
                message: format!("{lost} events are not in the status any more."),
                origin: EventOrigin::Framework,
            },
        });
        let known = self.seen.saturating_sub(shown.events_dropped);
        self.seen = self
            .seen
            .max(shown.events_dropped.saturating_add(events.len()));
        let events = events.into_iter().skip(known);
        warning.into_iter().chain(events).collect()
    }
}
