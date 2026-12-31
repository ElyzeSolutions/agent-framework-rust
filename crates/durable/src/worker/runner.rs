//! Runs single items for a host that has its own connection to the scheduler.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use durabletask::wire::work_item::Request;
use durabletask::wire::{
    ActivityRequest, EntityBatchRequest, EntityBatchResult, OrchestrationInstance,
    OrchestratorRequest, OrchestratorResponse, WorkItem,
};
use durabletask::worker_filters::Settlement;
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

use super::running::GIVE_BACK;
use super::{Fault, Signals, Tasks};
use crate::sdk_gaps::execute;

/// So many items run at the same time, and others wait. Each one holds a thread for blocking work. The pool of tokio has 512 of them, and
/// the code of an item needs some too, for example for a file or an address: without a free one, no item could end.
const ALL: u32 = 256;

/// Runs one item at a time for each call, without a connection to the scheduler. A host such as Azure Functions brings the item and
/// takes the answer.
///
/// At most 256 items run at the same time, and the next ones wait for a place. [`Fault::Redeliver`] says that the item is not done, and
/// that the scheduler must give it out again. A clone is the same runner.
///
/// When the caller drops a future of an item that runs, the code goes on to its end and keeps its place, and [`stop`](Self::stop) waits
/// for it.
#[derive(Clone)]
pub struct Runner {
    tasks: Arc<Tasks>,
    signals: Signals,
    /// Each running item holds one place.
    places: Arc<Semaphore>,
}

impl Runner {
    /// A runner of this code.
    #[must_use]
    pub fn new(tasks: Arc<Tasks>) -> Self {
        Self {
            tasks,
            signals: Signals::default(),
            places: Arc::new(Semaphore::new(ALL as usize)),
        }
    }

    /// Runs an orchestration until it must wait or ends.
    ///
    /// # Errors
    ///
    /// [`Fault::Redeliver`] when the runner stops, or when the history does not fit the code. A failure of the code is an answer.
    pub async fn orchestration(
        &self,
        request: OrchestratorRequest,
    ) -> Result<OrchestratorResponse, Fault> {
        match self.item(Request::OrchestratorRequest(request)).await? {
            Settlement::Orchestration(answer) => Ok(answer),
            _ => Err(Fault::Redeliver),
        }
    }

    /// Runs the operations of one entity. A failure of an operation is a part of the answer.
    ///
    /// # Errors
    ///
    /// [`Fault::Redeliver`] when the runner stops, or when an operation asked for it.
    pub async fn entity(&self, batch: EntityBatchRequest) -> Result<EntityBatchResult, Fault> {
        match self.item(Request::EntityRequest(batch)).await? {
            Settlement::Entity(answer) => Ok(answer),
            _ => Err(Fault::Redeliver),
        }
    }

    /// Runs one step of an orchestration. `instance` is the id of the orchestration. An empty `version` is the step without a version.
    ///
    /// # Errors
    ///
    /// The step failed, or [`Fault::Redeliver`] as for [`Self::entity`].
    pub async fn activity(
        &self,
        name: &str,
        version: &str,
        instance: &str,
        input: Value,
    ) -> Result<Value, Fault> {
        let request = ActivityRequest {
            name: name.to_owned(),
            version: (!version.is_empty()).then(|| version.to_owned()),
            input: Some(input.to_string()),
            orchestration_instance: Some(OrchestrationInstance {
                instance_id: instance.to_owned(),
                ..OrchestrationInstance::default()
            }),
            ..ActivityRequest::default()
        };
        let Settlement::Activity(answer) = self.item(Request::ActivityRequest(request)).await?
        else {
            return Err(Fault::Redeliver);
        };
        if let Some(failure) = answer.failure_details {
            return Err(failed(failure.error_message));
        }
        let result = answer.result.map(|text| serde_json::from_str(&text));
        let result = result
            .transpose()
            .map_err(|_| failed("The result of the step is not JSON."))?;
        Ok(result.unwrap_or_default())
    }

    async fn item(&self, request: Request) -> Result<Settlement, Fault> {
        // `stop` waits for all places, and it closes them at its end.
        let place = Arc::clone(&self.places).acquire_owned().await;
        let place = place.map_err(|_| Fault::Redeliver)?;
        if self.signals.closing.is_stopped() {
            return Err(Fault::Redeliver);
        }
        let item = WorkItem {
            request: Some(request),
            ..WorkItem::default()
        };
        let work = execute::execute(
            Arc::clone(&self.tasks),
            item,
            self.signals.clone(),
            Handle::current(),
        );
        // The code runs in a thread that nobody can stop. So its place belongs to a task of its own, and not to the caller.
        let done = tokio::spawn(async move {
            let _place = place;
            work.await
        });
        match done.await {
            Ok(Ok(answer)) => Ok(answer),
            Err(error) if error.is_panic() => Err(failed("The code of the step panicked.")),
            // The error can have a text of the program.
            Ok(Err(_)) | Err(_) => {
                tracing::warn!("an item of the scheduler goes back");
                Err(Fault::Redeliver)
            }
        }
    }

    /// Takes no new item and waits for the running ones. An item that needs longer than `grace` goes back to the scheduler.
    pub async fn stop(&self, grace: Duration) {
        self.signals.closing.stop("the runner stops");
        for (time, next) in [
            (grace, &self.signals.ending),
            (GIVE_BACK, &self.signals.killed),
        ] {
            if tokio::time::timeout(time, self.places.acquire_many(ALL))
                .await
                .is_ok()
            {
                return;
            }
            next.stop("the time of the runner is over");
        }
        let _all = self.places.acquire_many(ALL).await;
    }
}

impl fmt::Debug for Runner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Runner")
            .field("tasks", &self.tasks)
            .finish_non_exhaustive()
    }
}

fn failed(text: impl Into<String>) -> Fault {
    Fault::Failed(Error::new(ErrorKind::Other, text))
}
