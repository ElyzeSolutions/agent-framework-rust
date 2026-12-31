//! A worker for the scheduler in memory, with many items at the same time.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use durabletask::local_host::LocalHost;
use durabletask::wire::work_item::Request;
use durabletask::wire::{
    InstanceQuery, OrchestrationStatus, OrchestratorRequest, QueryInstancesRequest,
    StreamInstanceHistoryRequest, WorkItem,
};
use durabletask::worker_filters::Settlement;
use tokio::runtime::Handle;
use tokio::task::JoinSet;

use super::execute::execute;
use crate::backend::MemoryHub;
use crate::worker::{Signals, Tasks};

/// The clock can be moved by a test, and nobody tells the worker.
const LOOK: Duration = Duration::from_millis(10);
/// The time before an item that nobody could finish goes back.
const PAUSE: Duration = Duration::from_millis(50);

/// Prepares the worker.
pub(crate) fn run(
    hub: MemoryHub,
    tasks: Arc<Tasks>,
    parallel: u32,
    signals: Signals,
) -> Result<impl Future<Output = Result<()>> + Send + 'static> {
    if parallel == 0 {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "A worker needs at least one step at a time.",
        ));
    }
    let limit = usize::try_from(parallel).unwrap_or(usize::MAX);
    Ok(async move {
        let worker = Lease {
            number: hub.next_worker(),
            hub,
        };
        let mut changes = worker.hub.with_host(LocalHost::subscribe_work);
        let mut running = JoinSet::new();
        while !signals.killed.is_stopped() {
            let is_open = !signals.closing.is_stopped();
            if !is_open && running.is_empty() {
                break;
            }
            while is_open && running.len() < limit {
                let Some(item) = worker.next(&tasks) else {
                    break;
                };
                let work = finish(
                    worker.hub.clone(),
                    Arc::clone(&tasks),
                    item,
                    signals.clone(),
                );
                running.spawn(work);
            }
            tokio::select! {
                _ = signals.killed.stopped() => {}
                _ = signals.closing.stopped(), if is_open => {}
                Some(_) = running.join_next(), if !running.is_empty() => {}
                Ok(()) = changes.changed() => {}
                () = tokio::time::sleep(LOOK) => {}
            }
        }
        Ok(())
    })
}

/// The items of one worker. Without the worker they go back.
struct Lease {
    hub: MemoryHub,
    number: u64,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.hub.with_host(|host| host.close_stream(self.number));
    }
}

impl Lease {
    /// The next item that this worker has code for.
    fn next(&self, tasks: &Tasks) -> Option<WorkItem> {
        self.hub.with_host(|host| {
            let known = tasks.registry();
            let run = open_runs(host).into_iter().find_map(|(id, name, version)| {
                let is_known = known.has_orchestrator(&name, &version);
                is_known.then(|| host.lease(&id, self.number)).flatten()
            });
            if let Some(run) = run {
                return Some(run);
            }
            let is_known = host.queued_activities().first().is_some_and(|step| {
                known.has_activity(&step.name, step.version.as_deref().unwrap_or_default())
            });
            let step = is_known.then(|| host.lease_activity(self.number));
            step.flatten().or_else(|| host.lease_entity(self.number))
        })
    }
}

/// The orchestrations that did not end: id, name and version.
fn open_runs(host: &LocalHost) -> Vec<(String, String, String)> {
    let mut found = Vec::new();
    let mut token = None;
    loop {
        let query = InstanceQuery {
            runtime_status: vec![
                OrchestrationStatus::Pending.into(),
                OrchestrationStatus::Running.into(),
                OrchestrationStatus::Suspended.into(),
            ],
            max_instance_count: 1000,
            continuation_token: token,
            ..InstanceQuery::default()
        };
        let Ok(page) = host.query(QueryInstancesRequest { query: Some(query) }) else {
            return found;
        };
        let runs = page.orchestration_state.into_iter();
        found.extend(runs.map(|run| {
            let version = run.version.unwrap_or_default();
            (run.instance_id, run.name, version)
        }));
        token = page.continuation_token.filter(|token| !token.is_empty());
        if token.is_none() {
            return found;
        }
    }
}

async fn finish(hub: MemoryHub, tasks: Arc<Tasks>, mut item: WorkItem, signals: Signals) {
    let token = item.completion_token.clone();
    let kind = Kind::of(&item);
    if let Some(Request::OrchestratorRequest(request)) = &mut item.request
        && hub.with_host(|host| load_history(host, request)).is_err()
    {
        give_back(&hub, kind, &token).await;
        return;
    }
    let settled = match execute(tasks, item, signals.clone(), Handle::current()).await {
        // A dead process sends nothing.
        _ if signals.killed.is_stopped() => return,
        Ok(answer) => hub.with_host(|host| match answer {
            Settlement::Orchestration(answer) => host.complete(answer).is_ok(),
            Settlement::Activity(answer) => host.complete_activity(answer).is_ok(),
            Settlement::Entity(answer) => host.complete_entity(answer).is_ok(),
            Settlement::Abandon(_) => false,
        }),
        Err(_) => false,
    };
    if !settled {
        give_back(&hub, kind, &token).await;
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Orchestration,
    Activity,
    Entity,
}

impl Kind {
    const fn of(item: &WorkItem) -> Self {
        match item.request {
            Some(Request::OrchestratorRequest(_)) => Self::Orchestration,
            Some(Request::ActivityRequest(_)) => Self::Activity,
            _ => Self::Entity,
        }
    }
}

async fn give_back(hub: &MemoryHub, kind: Kind, token: &str) {
    tokio::time::sleep(PAUSE).await;
    // The item can belong to somebody else by now. Then there is nothing to give back.
    let _is_ours = hub.with_host(|host| match kind {
        Kind::Orchestration => host.abandon(token),
        Kind::Activity => host.abandon_activity(token),
        Kind::Entity => host.abandon_entity(token),
    });
}

/// A long history does not come with the item.
fn load_history(host: &LocalHost, request: &mut OrchestratorRequest) -> anyhow::Result<()> {
    if !request.requires_history_streaming {
        return Ok(());
    }
    let read = StreamInstanceHistoryRequest {
        instance_id: request.instance_id.clone(),
        execution_id: request.execution_id.clone(),
        for_work_item_processing: true,
    };
    let mut events = Vec::new();
    host.stream_history(&read, |chunk| {
        events.extend(chunk.events);
        Ok(())
    })
    .map_err(|_| anyhow::anyhow!("the history cannot be read"))?;
    request.past_events = events;
    request.requires_history_streaming = false;
    Ok(())
}
