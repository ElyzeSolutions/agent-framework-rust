//! Runs the code for one item of the scheduler.

use std::sync::Arc;

use anyhow::{Context as _, bail};
use durabletask::payload::PayloadCodec;
use durabletask::streamed_history::{HeldLocks, WorkerLimits};
use durabletask::wire::work_item::Request;
use durabletask::wire::{ActivityResponse, EntityBatchRequest, OperationInfo, WorkItem};
use durabletask::wire::{EntityBatchResult, TaskFailureDetails};
use durabletask::worker_filters::Settlement;
use tokio::runtime::Handle;

use super::async_handlers::{Delivery, with_delivery};
use crate::worker::{Signals, Tasks};

/// Runs the code in the runtime `handlers` and gives the answer for the scheduler. An error gives the item back.
pub(crate) async fn execute(
    tasks: Arc<Tasks>,
    mut item: WorkItem,
    signals: Signals,
    handlers: Handle,
) -> anyhow::Result<Settlement> {
    let token = std::mem::take(&mut item.completion_token);
    let delivery = Delivery::new(signals, handlers);
    let limits = WorkerLimits::default();
    match item.request.take().context("an item without a request")? {
        Request::OrchestratorRequest(request) => {
            blocking(&delivery, move || {
                let locks = HeldLocks::capture(&request.past_events, &request.new_events);
                let trace = request.orchestration_trace_context.clone();
                let mut answer = match tasks.find_replayed(&request) {
                    Some(code) => code(request)?,
                    None => tasks.registry().executor().orchestrate(request)?,
                };
                answer.orchestration_trace_context = trace;
                answer.completion_token = token;
                let answer = limits.complete(answer, locks)?.releasing_locks()?;
                Ok(Settlement::Orchestration(answer))
            })
            .await
        }
        Request::ActivityRequest(request) => {
            blocking(&delivery, move || {
                let mut answer = tasks.registry().executor().activity(request)?;
                answer.completion_token = token;
                Ok(Settlement::Activity(bounded(answer, limits)))
            })
            .await
        }
        Request::EntityRequest(batch) => {
            entity(tasks, delivery, batch, Vec::new(), token, limits).await
        }
        Request::EntityRequestV2(request) => {
            let (batch, routes) = request.into_batch()?;
            entity(tasks, delivery, batch, routes, token, limits).await
        }
        Request::HealthPing(_) => bail!("a ping has no code"),
    }
}

/// The scheduler refuses a larger answer, and would give the step out again for ever.
fn bounded(mut answer: ActivityResponse, limits: WorkerLimits) -> ActivityResponse {
    /// For the names and marks around the result.
    const FRAME: usize = 16 * 1024;
    let size = answer.result.as_ref().map_or(0, String::len);
    if size.saturating_add(FRAME) > limits.completion_bytes() {
        answer.result = None;
        answer.failure_details = Some(TaskFailureDetails {
            error_type: "ActivityResultTooLarge".to_owned(),
            error_message: format!("The result of the step is too large: {size} bytes."),
            is_non_retriable: true,
            ..TaskFailureDetails::default()
        });
    }
    answer
}

async fn entity(
    tasks: Arc<Tasks>,
    delivery: Delivery,
    batch: EntityBatchRequest,
    routes: Vec<OperationInfo>,
    token: String,
    limits: WorkerLimits,
) -> anyhow::Result<Settlement> {
    let run = async |batch: EntityBatchRequest, _: Vec<OperationInfo>| {
        let run = move || tasks.registry().entities.execute(batch, String::new());
        blocking::<EntityBatchResult>(&delivery, run).await
    };
    let codec = PayloadCodec::disabled();
    let size = limits.completion_bytes();
    let answer = codec.entity_response(batch, routes, token, size, run).await;
    Ok(Settlement::Entity(answer?))
}

async fn blocking<T: Send + 'static>(
    delivery: &Delivery,
    run: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    let own = delivery.clone();
    let done = tokio::task::spawn_blocking(move || with_delivery(own, run)).await;
    let answer = match done {
        Ok(answer) => answer?,
        // The worker of the SDK makes a failure of it.
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => return Err(error.into()),
    };
    if delivery.is_given_back() {
        bail!("the worker gives the item back");
    }
    Ok(answer)
}
