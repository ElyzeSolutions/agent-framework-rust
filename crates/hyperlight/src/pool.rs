//! The sandboxes that wait for more code.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::{BoxFuture, ToolError};
use agent_framework_tools::sandbox::HostCalls;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::control::Control;
use super::input::Input;
use super::worker::{Event, Job, Report, Worker};
use super::{AllowedDomain, Guest, HyperlightError, SandboxLimits, SandboxRuntime};

/// How many sandboxes stay ready.
const KEPT: usize = 4;

/// What a sandbox is made for. Runs with the same plan can use the same sandbox.
///
/// The tools count only by their names. Each run calls its own tools, so another tool with the same name needs no new sandbox.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Plan {
    pub(super) tools: Vec<String>,
    pub(super) has_files: bool,
    pub(super) input: Input,
    pub(super) domains: Vec<AllowedDomain>,
    pub(super) limits: SandboxLimits,
}

/// Starts sandboxes and uses them again. A copy is the same group, so many agents can share one.
///
/// The start of a virtual machine takes time. After a run, the sandbox goes back to its state from before the code, and it waits for the next
/// code with the same names of tools, the same files, the same network and the same limits. Runs for one sandbox wait for each other.
///
/// When all copies are gone, the sandboxes end by themselves.
#[derive(Clone)]
pub struct Sandboxes(Arc<Pool>);

struct Pool {
    runtime: Arc<dyn SandboxRuntime>,
    kept: usize,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    is_closed: bool,
    /// The one that was used last is at the end.
    workers: Vec<(Arc<Plan>, Arc<Worker>)>,
    /// These take no more runs, but their last one or their files can still be there.
    leaving: Vec<Arc<Worker>>,
}

impl State {
    /// Takes sandboxes that nobody can use any more out of the list.
    fn tidy(&mut self, kept: usize) {
        self.leaving.retain(|worker| !worker.is_gone());
        let extra = self.workers.len().saturating_sub(kept);
        for (place, (plan, worker)) in std::mem::take(&mut self.workers).into_iter().enumerate() {
            if place < extra || worker.is_retired() {
                worker.close();
                self.leaving.push(worker);
            } else {
                self.workers.push((plan, worker));
            }
        }
    }
}

impl fmt::Debug for Sandboxes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sandboxes")
            .field("kept", &self.0.kept)
            .field("ready", &self.ready())
            .finish_non_exhaustive()
    }
}

impl Sandboxes {
    /// A group that keeps up to 4 sandboxes.
    #[must_use]
    pub fn new(runtime: Arc<dyn SandboxRuntime>) -> Self {
        Self::with_kept(runtime, KEPT)
    }

    /// A group that keeps up to this many sandboxes, but at least one. When there are more, the one that nobody used for the longest time
    /// ends after its runs. Runs with different plans never wait for each other, so for a moment there can be more.
    #[must_use]
    pub fn with_kept(runtime: Arc<dyn SandboxRuntime>, kept: usize) -> Self {
        Self(Arc::new(Pool {
            runtime,
            kept: kept.max(1),
            state: Mutex::default(),
        }))
    }

    /// How many sandboxes stay ready for a run now.
    #[must_use]
    pub fn ready(&self) -> usize {
        let state = self.state();
        let workers = state.workers.iter();
        workers.filter(|(_, worker)| !worker.is_retired()).count()
    }

    /// Ends all sandboxes and waits until they and their files are gone. Runs that are in a sandbox come to their end first, and later ones
    /// get [`HyperlightError::Closed`]. A second call does nothing.
    pub async fn close(&self) {
        let workers = {
            let mut state = self.state();
            state.is_closed = true;
            state.tidy(0);
            state.leaving.clone()
        };
        for worker in workers {
            worker.gone().await;
        }
    }

    pub(super) fn guest(&self) -> Guest {
        self.0.runtime.guest()
    }

    /// Runs code. A drop of this future ends the code and its call of a tool.
    ///
    /// The inner error is the one of the code. The outer one comes from a tool that wants to stop the whole run.
    pub(super) async fn run(
        &self,
        plan: Arc<Plan>,
        code: &str,
        time: Duration,
        calls: &HostCalls,
    ) -> Result<Result<Report, HyperlightError>, ToolError> {
        loop {
            let worker = match self.worker(&plan) {
                Ok(worker) => worker,
                Err(error) => return Ok(Err(error)),
            };
            let control = Arc::new(Control::new(time));
            let _stop = StopOnDrop(Arc::clone(&control));
            let (events, mut told) = unbounded_channel();
            let job = Job {
                code: code.to_owned(),
                control,
                events,
            };
            // A sandbox can end while the run is in its queue. Then the run needs another one.
            if worker.send(job)
                && let Some(result) = follow(&mut told, calls).await?
            {
                return Ok(result);
            }
        }
    }

    /// The sandbox for this plan, or a new one.
    fn worker(&self, plan: &Arc<Plan>) -> Result<Arc<Worker>, HyperlightError> {
        let mut state = self.state();
        if state.is_closed {
            return Err(HyperlightError::Closed);
        }
        state.tidy(self.0.kept);
        let workers = &mut state.workers;
        let known = workers.iter().position(|(known, _)| known == plan);
        let entry = if let Some(place) = known {
            workers.remove(place)
        } else {
            // The start itself happens in the new thread, so nobody else waits for it.
            let worker = Worker::start(Arc::clone(&self.0.runtime), Arc::clone(plan));
            let worker = worker.map_err(|error| HyperlightError::Failed(error.to_string()))?;
            (Arc::clone(plan), Arc::new(worker))
        };
        let worker = Arc::clone(&entry.1);
        workers.push(entry);
        state.tidy(self.0.kept);
        Ok(worker)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct StopOnDrop(Arc<Control>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Answers the calls of a run until it is over. `None` when the run never began.
async fn follow(
    events: &mut UnboundedReceiver<Event>,
    calls: &HostCalls,
) -> Result<Option<Result<Report, HyperlightError>>, ToolError> {
    let mut has_begun = false;
    let mut call: Option<BoxFuture<'_, Result<(), ToolError>>> = None;
    loop {
        let running = async {
            match &mut call {
                Some(call) => call.await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            event = events.recv() => match event {
                Some(Event::Begun) => has_begun = true,
                Some(Event::Call { name, arguments, reply }) => {
                    // The code makes one call at a time. An older one has no reader any more.
                    call = Some(Box::pin(async move {
                        let answer = calls.call(&name, arguments).await?;
                        // The time of the run can be over.
                        let _ = reply.send(answer);
                        Ok(())
                    }));
                }
                Some(Event::Done(result)) => return Ok(Some(result)),
                None if has_begun => {
                    let text = "the sandbox ended in the middle of the run".to_owned();
                    return Ok(Some(Err(HyperlightError::Failed(text))));
                }
                None => return Ok(None),
            },
            result = running => {
                call = None;
                result?;
            }
        }
    }
}
