//! A sandbox without a virtual machine. Each code is the name of something that it does.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, ThreadId};
use std::time::Duration;

use agent_framework_hyperlight::{
    HostFailure, Interrupt, RunResult, Sandbox, SandboxError, SandboxRuntime, SandboxSetup,
    Sandboxes,
};
use serde_json::Value;

type Play = dyn Fn(&Stage, &str) -> Result<RunResult, SandboxError> + Send + Sync;
type Hook = dyn Fn(&Stage, &str) -> Result<(), SandboxError> + Send + Sync;

/// What a sandbox did.
#[derive(Debug, Clone)]
pub struct Event {
    /// The first sandbox has the number 1.
    pub sandbox: usize,
    /// `start`, `warm_up`, `save`, `restore`, `run` or `drop`.
    pub step: String,
    pub thread: ThreadId,
}

#[derive(Default)]
struct Seen {
    setups: Mutex<Vec<SandboxSetup>>,
    events: Mutex<Vec<Event>>,
    codes: Mutex<Vec<String>>,
    kills: AtomicUsize,
}

/// A runtime whose sandboxes do what a function says.
#[derive(Clone)]
pub struct Fake {
    play: Arc<Play>,
    hook: Arc<Hook>,
    has_late_files: bool,
    seen: Arc<Seen>,
}

impl Fake {
    pub fn new(
        play: impl Fn(&Stage, &str) -> Result<RunResult, SandboxError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            play: Arc::new(play),
            hook: Arc::new(|_, _| Ok(())),
            has_late_files: false,
            seen: Arc::default(),
        }
    }

    /// Runs this before each step.
    pub fn before(
        mut self,
        hook: impl Fn(&Stage, &str) -> Result<(), SandboxError> + Send + Sync + 'static,
    ) -> Self {
        self.hook = Arc::new(hook);
        self
    }

    /// Fails at this step.
    pub fn breaking(self, wanted: &'static str, error: SandboxError) -> Self {
        self.before(move |_, step| {
            if step == wanted {
                Err(error.clone())
            } else {
                Ok(())
            }
        })
    }

    /// Files can appear after a run.
    pub fn with_late_files(mut self) -> Self {
        self.has_late_files = true;
        self
    }

    pub fn sandboxes(&self) -> Sandboxes {
        Sandboxes::new(Arc::new(self.clone()))
    }

    /// What each sandbox got.
    pub fn setups(&self) -> Vec<SandboxSetup> {
        self.seen.setups.lock().unwrap().clone()
    }

    pub fn events(&self) -> Vec<Event> {
        self.seen.events.lock().unwrap().clone()
    }

    /// The steps of one sandbox.
    pub fn steps(&self, sandbox: usize) -> Vec<String> {
        let mut events = self.events();
        events.retain(|event| event.sandbox == sandbox);
        events.into_iter().map(|event| event.step).collect()
    }

    /// The codes that ran, without the ones for the start.
    pub fn codes(&self) -> Vec<String> {
        self.seen.codes.lock().unwrap().clone()
    }

    /// How often somebody tried to end a run.
    pub fn kills(&self) -> usize {
        self.seen.kills.load(Ordering::SeqCst)
    }
}

impl SandboxRuntime for Fake {
    fn start(&self, setup: SandboxSetup) -> Result<Box<dyn Sandbox>, SandboxError> {
        let number = {
            let mut setups = self.seen.setups.lock().unwrap();
            setups.push(setup.clone());
            setups.len()
        };
        let stage = Stage {
            number,
            setup,
            kill: Arc::new(Kill {
                seen: Arc::clone(&self.seen),
                is_busy: AtomicBool::new(false),
                is_killed: Mutex::new(false),
                changed: Condvar::new(),
            }),
        };
        let sandbox = FakeSandbox {
            fake: self.clone(),
            stage,
            is_warm: false,
        };
        sandbox.step("start")?;
        Ok(Box::new(sandbox))
    }
}

struct Kill {
    seen: Arc<Seen>,
    /// During the call of a tool, nobody can end the code.
    is_busy: AtomicBool,
    is_killed: Mutex<bool>,
    changed: Condvar,
}

impl Interrupt for Kill {
    fn kill(&self) -> bool {
        self.seen.kills.fetch_add(1, Ordering::SeqCst);
        if self.is_busy.load(Ordering::SeqCst) {
            return false;
        }
        *self.is_killed.lock().unwrap() = true;
        self.changed.notify_all();
        true
    }
}

/// What the code can reach.
pub struct Stage {
    pub number: usize,
    pub setup: SandboxSetup,
    kill: Arc<Kill>,
}

impl Stage {
    /// `call_tool(name, **arguments)`
    pub fn call(&self, name: &str, arguments: Value) -> Result<Value, HostFailure> {
        self.kill.is_busy.store(true, Ordering::SeqCst);
        let result = self.setup.host.call(name, arguments);
        self.kill.is_busy.store(false, Ordering::SeqCst);
        result
    }

    /// Work of this computer for the code, for example a request to a slow server. Nobody can end it.
    pub fn busy(&self, time: Duration) {
        self.kill.is_busy.store(true, Ordering::SeqCst);
        thread::sleep(time);
        self.kill.is_busy.store(false, Ordering::SeqCst);
    }

    /// The real folder of `/output`.
    pub fn output(&self) -> &Path {
        self.setup.output.as_deref().unwrap()
    }

    /// Writes a file below `/output`.
    pub fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.output().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// Code without an end.
    pub fn wait_for_kill(&self) -> SandboxError {
        let is_killed = self.kill.is_killed.lock().unwrap();
        let time = Duration::from_secs(10);
        let wait = self
            .kill
            .changed
            .wait_timeout_while(is_killed, time, |is_killed| !*is_killed);
        assert!(*wait.unwrap().0, "nobody ended the code");
        SandboxError::Interrupted
    }
}

struct FakeSandbox {
    fake: Fake,
    stage: Stage,
    is_warm: bool,
}

impl FakeSandbox {
    fn step(&self, step: &str) -> Result<(), SandboxError> {
        self.fake.seen.events.lock().unwrap().push(Event {
            sandbox: self.stage.number,
            step: step.to_owned(),
            thread: thread::current().id(),
        });
        (self.fake.hook)(&self.stage, step)
    }
}

impl Sandbox for FakeSandbox {
    fn interrupt(&self) -> Arc<dyn Interrupt> {
        Arc::clone(&self.stage.kill) as Arc<dyn Interrupt>
    }

    fn run(&mut self, code: &str) -> Result<RunResult, SandboxError> {
        if !self.is_warm {
            self.is_warm = true;
            assert_eq!(code, "None");
            self.step("warm_up")?;
            return Ok(said(""));
        }
        self.step("run")?;
        self.fake.seen.codes.lock().unwrap().push(code.to_owned());
        (self.fake.play)(&self.stage, code)
    }

    fn save(&mut self) -> Result<(), SandboxError> {
        self.step("save")
    }

    fn restore(&mut self) -> Result<(), SandboxError> {
        *self.stage.kill.is_killed.lock().unwrap() = false;
        self.step("restore")
    }

    fn has_late_files(&self) -> bool {
        self.fake.has_late_files
    }
}

impl Drop for FakeSandbox {
    fn drop(&mut self) {
        let _ = self.step("drop");
    }
}

/// The result of code that printed this.
pub fn said(text: impl Into<String>) -> RunResult {
    RunResult {
        is_success: true,
        stdout: text.into(),
        stderr: String::new(),
    }
}

/// The result of code with an exception.
pub fn raised(text: impl Into<String>) -> RunResult {
    RunResult {
        is_success: false,
        stdout: String::new(),
        stderr: text.into(),
    }
}
