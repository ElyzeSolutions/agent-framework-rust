//! Starts durable workflows, reads their outputs and answers their requests.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::finite_json;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::{DataValue, EventOrigin, RequestInfo, WorkflowEvent};
use futures_util::Stream;
use serde::{Deserialize as _, Serialize};
use serde_json::Value;

use super::progress::{RoundEvent, Shown};
use super::wire;
use crate::backend::{Backend, RunPhase, RunStart, RunState};
use crate::client::Polling;
use crate::invalid;
use crate::names::{
    AddressVersion, answer_event_name, check_instance_id, child_instance_id, orchestration_name,
    qualify_request_id, split_request_id,
};

/// Python waits this long for the end of a workflow.
const WAIT: Duration = Duration::from_mins(5);

/// A client of one durable workflow.
///
/// It checks that an instance belongs to its workflow. It does not know who asks: your program checks the right of a person to an
/// instance before it calls this client.
#[derive(Clone)]
pub struct WorkflowClient {
    backend: Arc<dyn Backend>,
    workflow: String,
    version: String,
    address: AddressVersion,
    polling: Polling,
}

impl WorkflowClient {
    /// A client of the workflow with this name.
    ///
    /// # Errors
    ///
    /// The name is not allowed.
    pub fn new(backend: impl Backend + 'static, workflow: impl Into<String>) -> Result<Self> {
        Self::shared(Arc::new(backend), workflow)
    }

    /// A client of a scheduler that other parts of the program use, too.
    ///
    /// # Errors
    ///
    /// The name is not allowed.
    pub fn shared(backend: Arc<dyn Backend>, workflow: impl Into<String>) -> Result<Self> {
        let (workflow, address) = (workflow.into(), AddressVersion::default());
        orchestration_name(&workflow, address)?;
        Ok(Self {
            backend,
            workflow,
            version: String::new(),
            address,
            polling: Polling::within(WAIT),
        })
    }

    /// Starts new runs with this version of the workflow. Runs of all versions can be read.
    #[must_use]
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// Sets the generation of the names, see [`DurableWorkflow::with_address`](super::DurableWorkflow::with_address).
    #[must_use]
    pub fn with_address(mut self, address: AddressVersion) -> Self {
        self.address = address;
        self
    }

    /// Sets how often the client looks, and how long [`outputs`](Self::outputs) waits. Default: 5 minutes.
    #[must_use]
    pub fn with_polling(mut self, polling: Polling) -> Self {
        self.polling = polling.checked();
        self
    }

    /// The name of the workflow.
    #[must_use]
    pub fn workflow(&self) -> &str {
        &self.workflow
    }

    /// Starts a run and gives its instance id. The id is random, so nobody can guess it.
    ///
    /// # Errors
    ///
    /// The input has no JSON form, or the scheduler did not take the start.
    pub async fn start(&self, input: impl Serialize) -> Result<String> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        self.start_as(&id, input).await?;
        Ok(id)
    }

    /// Starts a run under an id of your own. An id that is in use is an error, so a request that comes twice starts one run.
    ///
    /// # Errors
    ///
    /// As for [`start`](Self::start), and when the id is not allowed or in use.
    pub async fn start_as(&self, id: &str, input: impl Serialize) -> Result<()> {
        check_instance_id(id)?;
        let input = finite_json(&input)?;
        // The input can come from a stranger. Only an outer workflow may start an inner one.
        let input = wire::wrap(wire::without_marks(input));
        let name = orchestration_name(&self.workflow, self.address)?;
        let mut start = RunStart::new(id, name, Some(input));
        start.version.clone_from(&self.version);
        self.backend.start(start).await
    }

    /// Starts a run and waits for its outputs.
    ///
    /// # Errors
    ///
    /// As for [`start`](Self::start) and [`outputs`](Self::outputs).
    pub async fn run(&self, input: impl Serialize) -> Result<Vec<DataValue>> {
        let id = self.start(input).await?;
        self.outputs(&id).await
    }

    /// Waits for the end of a run and gives its outputs.
    ///
    /// # Errors
    ///
    /// The run failed or somebody ended it, it is not at its end in time, or it belongs to another workflow. After a timeout the run
    /// goes on, and you can wait again.
    pub async fn outputs(&self, id: &str) -> Result<Vec<DataValue>> {
        let mut pauses = self.polling.pauses();
        loop {
            let state = self.known(id).await?;
            match state.phase {
                RunPhase::Completed => return wire::outputs(state.output),
                phase if phase.is_final() => return Err(ended(&state)),
                _ => {}
            }
            let Some(pause) = pauses.next() else {
                let limit = self.polling.limit;
                let text = format!("Workflow '{id}' did not complete within {limit:?}.");
                return Err(Error::new(ErrorKind::TimedOut, text));
            };
            tokio::time::sleep(pause).await;
        }
    }

    /// How far a run is. `None`: this workflow has no such run.
    ///
    /// # Errors
    ///
    /// The scheduler did not answer.
    pub async fn phase(&self, id: &str) -> Result<Option<RunPhase>> {
        Ok(self.find(id).await?.map(|state| state.phase))
    }

    /// Gives the events of a run until its end. It looks at the status again and again, so an event comes a little later.
    ///
    /// The status has room for about 512 KiB of events. When events went away before this client saw them, it gets a warning in their
    /// place. The stream has no time limit; drop it when you have enough. A run that fails is no error of the stream: it has the
    /// event `executor_failed`, and [`outputs`](Self::outputs) gives the reason.
    pub fn stream(
        &self,
        id: impl Into<String>,
    ) -> impl Stream<Item = Result<RoundEvent>> + Send + 'static {
        let reader = Reader {
            client: self.clone(),
            id: id.into(),
            seen: 0,
            ready: VecDeque::new(),
            is_over: false,
            pause: Duration::ZERO,
        };
        futures_util::stream::try_unfold(reader, async |mut reader: Reader| {
            Ok(reader.next().await?.map(|event| (event, reader)))
        })
    }

    /// The open requests of a run and of the workflows inside of it. The id of each one is for [`answer`](Self::answer).
    ///
    /// # Errors
    ///
    /// The scheduler did not answer.
    pub async fn requests(&self, id: &str) -> Result<Vec<RequestInfo>> {
        let mut found = Vec::new();
        let Some(state) = self.find(id).await? else {
            return Ok(found);
        };
        let mut open = VecDeque::from([(state, String::new())]);
        while let Some((state, path)) = open.pop_front() {
            if state.phase.is_final() {
                continue;
            }
            let shown = shown(&state);
            found.extend(
                shown
                    .pending_requests
                    .into_iter()
                    .map(|request| RequestInfo {
                        request_id: format!("{path}{}", request.request_id),
                        ..request
                    }),
            );
            for (executor, children) in shown.subworkflows {
                for number in children.keys().filter_map(|number| number.parse().ok()) {
                    if let Some(child) = self.child(&state, &executor, number).await? {
                        let path = format!("{path}{}", qualify_request_id(&executor, number, ""));
                        open.push_back((child, path));
                    }
                }
            }
        }
        Ok(found)
    }

    /// Answers a request. `Ok` says that the scheduler has the answer. When it does not fit the request, the request stays open.
    ///
    /// # Errors
    ///
    /// The run ended or belongs to another workflow, the request is in an inner workflow that does not run, or the answer has no JSON
    /// form.
    pub async fn answer(&self, id: &str, request: &str, answer: impl Serialize) -> Result<()> {
        let answer = finite_json(&answer)?;
        let mut state = self.known(id).await?;
        let mut rest = request;
        loop {
            if state.phase.is_final() {
                return Err(invalid(format!(
                    "Instance '{}' has a terminal runtime status.",
                    state.id
                )));
            }
            // The id of a request can look like a path, and the request itself counts first.
            let shown = shown(&state);
            let is_own = shown
                .pending_requests
                .iter()
                .any(|one| one.request_id == rest);
            let Some(hop) = split_request_id(rest).filter(|_| !is_own) else {
                break;
            };
            let runs = shown.subworkflows.get(hop.executor);
            let runs = runs.is_some_and(|runs| runs.contains_key(&hop.ordinal.to_string()));
            let child = if runs {
                self.child(&state, hop.executor, hop.ordinal).await?
            } else {
                None
            };
            state = child.ok_or_else(|| {
                invalid(format!(
                    "No active sub-workflow '{}' (ordinal {}) found for instance '{}'.",
                    hop.executor, hop.ordinal, state.id
                ))
            })?;
            rest = hop.request;
        }
        if rest.is_empty() {
            return Err(invalid("The id of the request is empty."));
        }
        let event = answer_event_name(rest);
        self.backend.raise(&state.id, &event, Some(answer)).await
    }

    /// Ends a run and the workflows inside of it. A step that runs now is not interrupted.
    ///
    /// # Errors
    ///
    /// The run belongs to another workflow, or the scheduler did not answer.
    pub async fn terminate(&self, id: &str) -> Result<()> {
        self.known(id).await?;
        self.backend.terminate(id).await
    }

    /// The state of a run of this workflow.
    async fn find(&self, id: &str) -> Result<Option<RunState>> {
        let name = orchestration_name(&self.workflow, self.address)?;
        let state = self.backend.run(id).await?;
        Ok(state.filter(|state| state.name.eq_ignore_ascii_case(&name)))
    }

    /// The error does not say whether another workflow has the instance.
    async fn known(&self, id: &str) -> Result<RunState> {
        self.find(id).await?.ok_or_else(|| {
            invalid(format!(
                "Instance '{id}' does not belong to the targeted workflow."
            ))
        })
    }

    /// The state of an inner workflow. Its id is computed and not read, so a status can never lead to the run of somebody else.
    async fn child(
        &self,
        parent: &RunState,
        executor: &str,
        number: u64,
    ) -> Result<Option<RunState>> {
        let id = child_instance_id(&parent.id, executor, number)?;
        let state = self.backend.run(&id).await?;
        Ok(state.filter(|state| {
            let above = state.parent.as_ref();
            above.is_none_or(|above| *above == parent.id)
        }))
    }
}

/// A status that has another form counts as empty.
fn shown(state: &RunState) -> Shown {
    let status = state.status.clone().unwrap_or(Value::Null);
    Shown::deserialize(status).unwrap_or_default()
}

fn ended(state: &RunState) -> Error {
    let reason = state
        .failure
        .as_ref()
        .map(|failure| failure.message.as_str());
    let text = format!(
        "Workflow '{}' ended with status {:?}: {}",
        state.id,
        state.phase,
        reason.unwrap_or("no reason")
    );
    let kind = match state.phase {
        RunPhase::Terminated | RunPhase::Cancelled => ErrorKind::Cancelled,
        _ => ErrorKind::Workflow,
    };
    Error::new(kind, text)
}

/// Reads events out of the status.
struct Reader {
    client: WorkflowClient,
    id: String,
    /// How many events of the run this reader knows.
    seen: usize,
    ready: VecDeque<RoundEvent>,
    is_over: bool,
    pause: Duration,
}

impl Reader {
    async fn next(&mut self) -> Result<Option<RoundEvent>> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Ok(Some(event));
            }
            if self.is_over {
                return Ok(None);
            }
            tokio::time::sleep(self.pause).await;
            let state = self.client.known(&self.id).await?;
            self.is_over = state.phase.is_final();
            self.take(shown(&state));
            let polling = self.client.polling;
            self.pause = if self.ready.is_empty() {
                self.pause
                    .saturating_mul(2)
                    .clamp(polling.first, polling.longest)
            } else {
                polling.first
            };
        }
    }

    fn take(&mut self, shown: Shown) {
        let events = shown.events.unwrap_or_default();
        let lost = shown.events_dropped.saturating_sub(self.seen);
        if lost > 0 {
            self.ready.push_back(RoundEvent {
                iteration: events.first().map_or(0, |event| event.iteration),
                event: WorkflowEvent::Warning {
                    message: format!("{lost} events are not in the status any more."),
                    origin: EventOrigin::Framework,
                },
            });
        }
        let known = self.seen.saturating_sub(shown.events_dropped);
        let end = shown.events_dropped.saturating_add(events.len());
        self.seen = self.seen.max(end);
        self.ready.extend(events.into_iter().skip(known));
    }
}

impl fmt::Debug for WorkflowClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowClient")
            .field("workflow", &self.workflow)
            .field("version", &self.version)
            .field("address", &self.address)
            .field("polling", &self.polling)
            .finish_non_exhaustive()
    }
}
