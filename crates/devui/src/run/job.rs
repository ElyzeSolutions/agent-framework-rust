//! One run, from its first event to the last one.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::StopToken;
use agent_framework_core::telemetry::error_name;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_hosting::{Outlet, sse};
use serde_json::Value;
use tracing::Instrument as _;

use super::active::ActivePlace;
use super::{RunOrder, Runner};
use crate::entity::EntityBody;
use crate::json::Json as _;
use crate::map::Mapper;
use crate::trace::Traces;

/// How long a run can go on after somebody stopped it. A normal agent ends at once; this is for one that does not listen.
const GRACE: Duration = Duration::from_secs(5);

/// Why a run failed.
#[derive(Debug)]
pub(super) struct Failure {
    /// What failed, for example `Agent execution`.
    pub what: &'static str,
    /// The error.
    pub error: Error,
    /// The text of the event `error`, when the text of the error is not enough.
    pub text: Option<String>,
}

impl Failure {
    pub(super) const fn new(what: &'static str, error: Error) -> Self {
        Self {
            what,
            error,
            text: None,
        }
    }
}

pub(super) struct Job {
    pub runner: Arc<Runner>,
    pub order: RunOrder,
    pub entity_id: String,
    pub stop: StopToken,
    pub mapper: Mapper,
    pub traces: Traces,
    out: Outlet<Value>,
    place: ActivePlace,
}

impl Job {
    /// The whole run. It never fails: an error is an event.
    pub(super) async fn run(
        runner: Arc<Runner>,
        order: RunOrder,
        entity_id: String,
        response_id: String,
        stop: StopToken,
        out: Outlet<Value>,
        place: ActivePlace,
    ) {
        let traces = Traces::start(&response_id, &entity_id);
        let mapper = Mapper::new(Some(&response_id), order.model.as_deref());
        let mut job = Self {
            mapper: if runner.shows_errors {
                mapper
            } else {
                mapper.without_error_texts()
            },
            traces: traces.clone(),
            runner,
            order,
            entity_id,
            stop,
            out,
            place,
        };
        let last = async {
            let stop = job.stop.clone();
            let late = async {
                stop.stopped().await;
                tokio::time::sleep(GRACE).await;
            };
            let result = tokio::select! {
                biased;
                result = job.work() => result,
                () = late => {
                    let text = "The run did not end after it was stopped.";
                    Err(Failure::new("Execution", Error::new(ErrorKind::Other, text)))
                }
            };
            job.end(result).await
        };
        let last = last.instrument(traces.span().clone()).await;
        job.push(last).await;
    }

    async fn work(&mut self) -> Result<(), Failure> {
        let entity = self.runner.registry.load(&self.entity_id).await;
        let entity = entity.map_err(|error| Failure::new("Entity loading", error))?;
        match entity.body() {
            EntityBody::Agent(agent) => self.agent(agent).await,
            EntityBody::Workflow(workflow) => self.workflow(&entity, workflow).await,
        }
    }

    /// The last events of the run. It gives the very last one.
    async fn end(&mut self, result: Result<(), Failure>) -> Value {
        self.send(|_| Vec::new()).await;
        let Err(failure) = result else {
            return self.mapper.finish();
        };
        let entity_id = self.entity_id.as_str();
        if self.stop.is_stopped() {
            tracing::info!(entity_id, "a run was stopped");
            return self.mapper.cancel();
        }
        let error = &failure.error;
        // Safe in a log: `what` is a text of this program.
        tracing::error!(
            entity_id,
            error = error_name(error),
            "{} failed",
            failure.what
        );
        let (short, long) = if self.runner.shows_errors {
            let long = format!("{} error: {error}", failure.what);
            (error.to_string(), failure.text.unwrap_or(long))
        } else {
            let text = format!("{} failed", failure.what);
            (text.clone(), text)
        };
        // The reader gets one last event, and it has this failure.
        self.send(|mapper| {
            mapper.fail(&short);
            mapper.error(&long, None)
        })
        .await;
        self.mapper.finish()
    }

    /// Gives events to the reader, after the spans that ended before them.
    ///
    /// The mapper makes the events after the spans, so each event has a higher number than the one before. The screen takes an event
    /// with a lower number for an old one and does not show it.
    pub(super) async fn send(&mut self, make: impl FnOnce(&mut Mapper) -> Vec<Value> + Send) {
        for span in self.traces.drain() {
            for event in self.mapper.trace(&span) {
                self.push(event).await;
            }
        }
        for event in make(&mut self.mapper) {
            self.push(event).await;
        }
    }

    async fn push(&self, event: Value) {
        // The screen shows them again with the conversation.
        if event.at("type") == "response.trace.completed" {
            let id = self.order.conversation.as_deref();
            if let Some(conversation) = id.and_then(|id| self.runner.conversations.get(id)) {
                conversation.add_trace(event.at("data").clone());
            }
        }
        if let Ok(frame) = sse::data(&event) {
            self.place.write(&frame);
        } else {
            tracing::warn!("an event has no JSON form");
        }
        self.out.send(event).await;
    }
}
