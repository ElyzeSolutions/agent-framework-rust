//! The thread of one sandbox. A virtual machine must stay on the thread that started it, so everything about it happens here.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use agent_framework_core::types::{Content, JsonMap};
use tokio::sync::{mpsc, watch};

use super::control::Control;
use super::folders::Folders;
use super::host::{HostTools, Line, Reply};
use super::output::{collect, collect_late, most_entries};
use super::pool::Plan;
use super::{
    AllowedDomain, HyperlightError, RunResult, Sandbox, SandboxError, SandboxRuntime, SandboxSetup,
};

/// Libraries for virtual machines need more than the usual 2 MiB.
const STACK: usize = 8 * 1024 * 1024;

/// What a run tells its caller.
pub(super) enum Event {
    /// The run is no longer in the queue.
    Begun,
    /// The code calls a tool.
    Call {
        name: String,
        arguments: JsonMap,
        reply: Reply,
    },
    /// The run is over.
    Done(Result<Report, HyperlightError>),
}

/// What came out of a run.
#[derive(Debug)]
#[non_exhaustive]
pub struct Report {
    /// What the code gave.
    pub result: RunResult,
    /// Its files, or why it gets none.
    pub files: Result<Vec<Content>, String>,
}

impl Report {
    /// What came out of a run.
    #[must_use]
    pub fn new(result: RunResult, files: Result<Vec<Content>, String>) -> Self {
        Self { result, files }
    }
}

pub(super) struct Job {
    pub(super) code: String,
    pub(super) control: Arc<Control>,
    pub(super) events: mpsc::UnboundedSender<Event>,
}

/// The queue of a sandbox. The thread ends when the last copy goes away.
#[derive(Debug)]
pub(super) struct Worker {
    jobs: Mutex<Option<Sender<Job>>>,
    is_retired: Arc<AtomicBool>,
    gone: watch::Receiver<()>,
}

impl Worker {
    pub(super) fn start(runtime: Arc<dyn SandboxRuntime>, plan: Arc<Plan>) -> io::Result<Self> {
        let (sender, jobs) = channel();
        let jobs = Queue(Mutex::new(Some(jobs)));
        let is_retired = Arc::new(AtomicBool::new(false));
        let (alive, gone) = watch::channel(());
        let retire = Retire(Arc::clone(&is_retired));
        let thread = thread::Builder::new().name("hyperlight".to_owned());
        thread.stack_size(STACK).spawn(move || {
            // The last one to go, after the sandbox and its files.
            let _alive = alive;
            let place = Place {
                runtime,
                plan,
                open: None,
            };
            place.work(&jobs, &retire);
        })?;
        Ok(Self {
            jobs: Mutex::new(Some(sender)),
            is_retired,
            gone,
        })
    }

    /// Puts a run into the queue. The answer is false when the sandbox takes no more runs.
    pub(super) fn send(&self, job: Job) -> bool {
        let jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        let is_sent = jobs.as_ref().is_some_and(|jobs| jobs.send(job).is_ok());
        if !is_sent {
            self.is_retired.store(true, Ordering::Release);
        }
        is_sent
    }

    pub(super) fn is_retired(&self) -> bool {
        self.is_retired.load(Ordering::Acquire)
    }

    /// Takes no more runs. The ones in the queue still come to their end.
    pub(super) fn close(&self) {
        let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        *jobs = None;
    }

    /// Whether the sandbox and its files are gone.
    pub(super) fn is_gone(&self) -> bool {
        self.gone.has_changed().is_err()
    }

    /// Waits until the sandbox and its files are gone.
    pub(super) async fn gone(&self) {
        let mut gone = self.gone.clone();
        // An error says that the thread ended.
        while gone.changed().await.is_ok() {}
    }
}

/// The runs that wait. When it closes, the ones in it go to a new sandbox at once.
struct Queue(Mutex<Option<Receiver<Job>>>);

impl Queue {
    /// Waits for the next run. `None` when no more come.
    fn next(&self) -> Option<Job> {
        self.jobs().as_ref()?.recv().ok()
    }

    /// Only for the time of a run: else it waits as long as [`Queue::next`].
    fn close(&self) {
        *self.jobs() = None;
    }

    fn jobs(&self) -> MutexGuard<'_, Option<Receiver<Job>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Says that the sandbox takes no more runs, also after a panic.
struct Retire(Arc<AtomicBool>);

impl Retire {
    fn now(&self) {
        self.0.store(true, Ordering::Release);
    }
}

impl Drop for Retire {
    fn drop(&mut self) {
        self.now();
    }
}

/// A sandbox that runs. The sandbox goes away before its files.
struct Open {
    sandbox: Box<dyn Sandbox>,
    host: HostTools,
    folders: Option<Folders>,
}

impl Open {
    fn restored(
        mut self,
        control: &Control,
        give_up: &(dyn Fn() + Sync),
    ) -> Result<Self, SandboxError> {
        control.prepare(give_up, || self.sandbox.restore())?;
        Ok(self)
    }
}

struct Place {
    runtime: Arc<dyn SandboxRuntime>,
    plan: Arc<Plan>,
    open: Option<Open>,
}

impl Place {
    fn work(mut self, jobs: &Queue, retire: &Retire) {
        while let Some(job) = jobs.next() {
            // Its caller did not wait for it.
            if job.control.is_stopped() {
                continue;
            }
            let _ = job.events.send(Event::Begun);
            let give_up = || {
                retire.now();
                jobs.close();
                let _ = job.events.send(Event::Done(Err(HyperlightError::Timeout)));
            };
            let (result, is_clean) = self.run(&job, &give_up);
            if !is_clean {
                retire.now();
            }
            let _ = job.events.send(Event::Done(result));
            let folders = self.open.as_mut().and_then(|open| open.folders.as_mut());
            // The caller does not wait for this.
            if !is_clean || folders.is_some_and(|folders| folders.empty_trash().is_err()) {
                break;
            }
        }
        retire.now();
        jobs.close();
    }

    /// Runs one code. The second value says whether the sandbox can run another one.
    fn run(
        &mut self,
        job: &Job,
        give_up: &(dyn Fn() + Sync),
    ) -> (Result<Report, HyperlightError>, bool) {
        job.control.begin();
        // A sandbox that cannot go back to its saved state is broken, and that is no fault of this run.
        let ready = self.open.take();
        let ready = ready.and_then(|open| open.restored(&job.control, give_up).ok());
        let open = match ready {
            Some(open) => Ok(open),
            None => self
                .start(&job.control, give_up)
                .and_then(|open| open.restored(&job.control, give_up).map_err(failure)),
        };
        let open = match open {
            Ok(open) => self.open.insert(open),
            Err(error) => return (Err(error), false),
        };
        let connected = open.host.connect(Line {
            events: job.events.clone(),
            control: Arc::clone(&job.control),
        });
        let result = job.control.run(&mut *open.sandbox, &job.code, give_up);
        drop(connected);
        // A run that was ended is no reason for a new sandbox: the next one starts from the saved state.
        let mut is_clean = matches!(result, Ok(_) | Err(SandboxError::Interrupted));
        let report = result.map_err(failure).map(|result| {
            let has_late_files = open.sandbox.has_late_files();
            let files = open.folders.as_ref().map(|folders| {
                let collect = if has_late_files {
                    collect_late
                } else {
                    collect
                };
                let files = collect(&folders.output(), &self.plan.limits);
                is_clean &= match &files {
                    Ok(files) => !(has_late_files && files.is_empty()),
                    Err(_) => false,
                };
                files
            });
            Report {
                result,
                files: files.unwrap_or_else(|| Ok(Vec::new())),
            }
        });
        if let Some(folders) = &mut open.folders {
            let most = most_entries(&self.plan.limits);
            is_clean &= folders.clear_output(most).is_ok();
        }
        (report, is_clean)
    }

    /// Starts the sandbox and saves its state.
    fn start(
        &self,
        control: &Control,
        give_up: &(dyn Fn() + Sync),
    ) -> Result<Open, HyperlightError> {
        let known = &self.plan.domains;
        match self.start_with(control, known.clone(), give_up) {
            Err(SandboxError::NeedsAddresses(_)) if !known.is_empty() => {
                let domains = known
                    .iter()
                    .flat_map(|domain| ["http", "https"].map(|scheme| domain.with_scheme(scheme)));
                self.start_with(control, domains.collect(), give_up)
            }
            result => result,
        }
        .map_err(failure)
    }

    fn start_with(
        &self,
        control: &Control,
        domains: Vec<AllowedDomain>,
        give_up: &(dyn Fn() + Sync),
    ) -> Result<Open, SandboxError> {
        control.check().map_err(|_| SandboxError::Interrupted)?;
        let mut open = control.prepare(give_up, || self.open(domains))?;
        control.run(&mut *open.sandbox, &self.runtime.guest().warm_up, give_up)?;
        control.prepare(give_up, || open.sandbox.save())?;
        control.check().map_err(|_| SandboxError::Interrupted)?;
        Ok(open)
    }

    fn open(&self, domains: Vec<AllowedDomain>) -> Result<Open, SandboxError> {
        let failed = |error: io::Error| SandboxError::Failed(error.to_string());
        let folders = if self.plan.has_files {
            let folders = Folders::new().map_err(failed)?;
            let copied = self.plan.input.copy_to(&folders.input());
            copied.map_err(|error| SandboxError::Failed(error.to_string()))?;
            Some(folders)
        } else {
            None
        };
        let host = HostTools::default();
        let setup = SandboxSetup {
            tools: self.plan.tools.clone(),
            host: host.clone(),
            input: folders.as_ref().map(Folders::input),
            output: folders.as_ref().map(Folders::output),
            domains,
            limits: self.plan.limits.clone(),
        };
        Ok(Open {
            sandbox: self.runtime.start(setup)?,
            host,
            folders,
        })
    }
}

/// Only the end of the time interrupts a run that still has a caller.
fn failure(error: SandboxError) -> HyperlightError {
    match error {
        SandboxError::Unavailable(text) => HyperlightError::Unavailable(text),
        SandboxError::Interrupted => HyperlightError::Timeout,
        SandboxError::NeedsAddresses(text) | SandboxError::Failed(text) => {
            HyperlightError::Failed(text)
        }
    }
}
