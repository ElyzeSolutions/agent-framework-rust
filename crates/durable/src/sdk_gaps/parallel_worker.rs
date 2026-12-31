//! A worker with many items at the same time, for the real scheduler.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use durabletask::Client;
use durabletask::session_recovery::Session;
use durabletask::task_registry::Registration;
use durabletask::worker_drain::worker_run;
use durabletask::worker_filters::Admission;
use durabletask::worker_options::{Registry, WorkerOptions};
use tokio::runtime::Handle;

use super::{execute, names};
use crate::backend::fault;
use crate::worker::{Signals, Tasks};

/// Prepares the worker. The future ends when somebody stops it, or after an error that a new connection cannot mend.
pub(crate) fn run(
    client: &Client,
    tasks: Arc<Tasks>,
    parallel: u32,
    signals: Signals,
) -> Result<impl Future<Output = Result<()>> + Send + 'static> {
    let wrong = |_| {
        Error::new(
            ErrorKind::InvalidValue,
            "The settings or the names of the worker cannot be used.",
        )
    };
    let parallel = i64::from(parallel);
    let options = WorkerOptions {
        orchestrations: parallel,
        activities: parallel,
        entities: parallel,
        ..WorkerOptions::default()
    };
    let admission = Admission::new(options, registry(&tasks), None).map_err(wrong)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let session = Session::new(client.clone(), &id, admission).map_err(wrong)?;
    let handlers = Handle::current();
    Ok(on_own_thread(move || async move {
        let (run, handle) = worker_run();
        let own = signals.clone();
        let work = session.run(run, 0, move |item| {
            execute::execute(Arc::clone(&tasks), item, own.clone(), handlers.clone())
        });
        tokio::pin!(work);
        let mut is_closing = false;
        loop {
            tokio::select! {
                biased;
                _ = signals.killed.stopped() => return Ok(()),
                _ = signals.closing.stopped(), if !is_closing => {
                    is_closing = true;
                    handle.stop();
                }
                ended = &mut work => {
                    return ended.map_err(|error| fault("give work to this worker", &error));
                }
            }
        }
    }))
}

/// The work of the SDK cannot move between threads, so it gets one of its own. The code of the program runs in the runtime of the caller.
async fn on_own_thread<F: Future<Output = Result<()>>>(
    work: impl FnOnce() -> F + Send + 'static,
) -> Result<()> {
    let (done, ended) = tokio::sync::oneshot::channel();
    let failed = |_| Error::new(ErrorKind::Other, "The thread of the worker cannot start.");
    let thread = std::thread::Builder::new().name("durable-worker".to_owned());
    let started = thread.spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let result = match runtime {
            Ok(runtime) => {
                let result = runtime.block_on(work());
                // A step of the program that does not look at its end must not hold the thread.
                runtime.shutdown_background();
                result
            }
            Err(error) => Err(failed(error)),
        };
        // Nobody waits any more: the worker was dropped.
        let _is_read = done.send(result);
    });
    started.map_err(failed)?;
    let stopped = |_| Error::new(ErrorKind::Other, "The worker panicked.");
    ended.await.map_err(stopped)?
}

fn registry(tasks: &Tasks) -> Registry<'static> {
    let known = tasks.registry().snapshot();
    let pairs = |list: Vec<Registration>| -> &'static [(&'static str, &'static str)] {
        let pairs = list.into_iter();
        let pairs = pairs.map(|one| (names::one(one.name), names::one(one.version)));
        Vec::leak(pairs.collect())
    };
    Registry {
        orchestrations: pairs(known.orchestrators),
        activities: pairs(known.activities),
        entities: names::for_ever(known.entities),
    }
}
