//! A shell that stays open between commands.

mod feed;
mod live;
mod output;
mod script;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::Mutex;
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use super::buffer::OutputLimits;
use super::capture::within;
use super::host::{Names, Variables};
use super::resolve::is_powershell;
use super::stateless::{POWERSHELL_UTF8, program};
use super::{ShellError, ShellResult};
use crate::process::GRACE;
use feed::Answer;
use live::Live;

pub use feed::{SessionOutput, Stream};
pub use output::{CommandOutput, parse_status};
pub use script::{Dialect, command_script, dialect_script};

/// The files that a shell reads at its start run before the first answer.
const DIALECT_TIME: Duration = Duration::from_secs(30);
/// How much of the error output explains why a shell does not fit.
const DIALECT_ERROR_LETTERS: usize = 200;
/// The end comes through one pipe and errors through the other, so errors can come a little later.
const LATE_ERRORS: Duration = Duration::from_millis(50);
/// A command that writes this many times its limit before its end is stopped.
const HARD_LIMIT: u64 = 4;
/// The exit code of a command that was ended after its time.
const TIMED_OUT: i32 = 124;

/// How a session starts its shell.
#[derive(Clone)]
pub struct SessionOptions {
    /// The working directory at the start. Without one it is the directory of this process.
    pub workdir: Option<PathBuf>,
    /// All variables of the shell. Without them it gets the ones of this process.
    pub variables: Option<Variables>,
    /// How much of each output of a command is kept.
    pub limits: OutputLimits,
    /// How much of the answer to the question for the working directory is kept.
    pub probe_limit: usize,
    /// Starts a new shell after each timeout. On Windows this is always so: a shell that gets the signal can still end later.
    pub close_after_timeout: bool,
}

impl Default for SessionOptions {
    /// Everything from this process, and 64 KiB for each output.
    fn default() -> Self {
        Self {
            workdir: None,
            variables: None,
            limits: OutputLimits::default(),
            probe_limit: 64 * 1024,
            close_after_timeout: cfg!(windows),
        }
    }
}

impl fmt::Debug for SessionOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionOptions")
            .field("workdir", &self.workdir)
            .field("variables", &Names(self.variables.as_ref()))
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// A shell that runs one command after the other. The directory, variables and functions stay between the commands.
///
/// It belongs to one conversation of one person: every command sees what the earlier ones left behind. Commands that come at the same time
/// wait for each other. The shell starts with the first command, and again after it ended.
///
/// When a session or a running [`Self::run`] is dropped, the shell and everything that it started end at once.
#[derive(Debug)]
pub struct ShellSession {
    shell: Vec<String>,
    options: SessionOptions,
    /// One command at a time.
    turn: Mutex<()>,
    /// Held during a start and a close.
    live: Mutex<Option<Arc<Live>>>,
    /// Changes with each close, so a command that waited during a close does not start a new shell.
    closes: AtomicU64,
    /// A command was dropped before its end.
    has_dropped: AtomicBool,
}

/// One text for the shell.
struct Job<'a> {
    command: &'a str,
    timeout: Option<Duration>,
    limits: OutputLimits,
    late_errors: bool,
}

impl ShellSession {
    /// A session with the shell of [`resolve_shell`](super::parts::resolve_shell). It does not start the shell.
    ///
    /// # Errors
    ///
    /// A limit is 0.
    pub fn new(shell: Vec<String>, options: SessionOptions) -> Result<Self, ShellError> {
        options.limits.check()?;
        Ok(Self {
            shell,
            options,
            turn: Mutex::default(),
            live: Mutex::default(),
            closes: AtomicU64::new(0),
            has_dropped: AtomicBool::new(false),
        })
    }

    /// Starts the shell if it does not run.
    ///
    /// # Errors
    ///
    /// The shell cannot start, or it is no shell that a session can use.
    pub async fn start(&self) -> Result<(), ShellError> {
        self.running().await.map(drop)
    }

    /// Ends the shell and everything that it started. Commands that wait now get an error. A later command starts a new shell.
    pub async fn close(&self) {
        self.closes.fetch_add(1, Ordering::AcqRel);
        let mut slot = self.live.lock().await;
        // Commands that came during the close are refused too. It counts before the next shell can start.
        let _again = CountOnDrop(&self.closes);
        if let Some(live) = slot.take() {
            live.close().await;
        }
    }

    /// The id of the process of the shell, when it runs.
    pub async fn process_id(&self) -> Option<u32> {
        let live = self.live.lock().await;
        let live = live.as_ref().filter(|live| live.is_running());
        live.map(|live| live.process.id())
    }

    /// Whether a command was dropped before its end. One that only waited for its turn does not count.
    pub(super) fn has_dropped(&self) -> bool {
        self.has_dropped.load(Ordering::Acquire)
    }

    /// The outputs of the shell that runs now, for example to see that a command wrote something.
    pub async fn output(&self) -> Option<Arc<SessionOutput>> {
        let live = self.live.lock().await;
        live.as_ref().map(|live| Arc::clone(&live.output))
    }

    /// Runs a command after all earlier ones.
    ///
    /// After its time the command gets the signal of `Ctrl+C`. If the shell does not come back within 2 seconds, it ends with everything
    /// that it started, and the next command gets a new one.
    ///
    /// # Errors
    ///
    /// The shell cannot start, it ended during the command, or [`Self::close`] was called.
    pub async fn run(
        &self,
        command: &str,
        timeout: Option<Duration>,
    ) -> Result<ShellResult, ShellError> {
        let (_turn, live) = self.turn().await?;
        self.job(&live, self.command(command, timeout)).await
    }

    /// Runs a command, and before it asks the shell for the directory where it starts. Both share the time.
    ///
    /// `probe` is a command that writes the directory. Without it the shell writes its current one. `workdir` gets the directory before the
    /// command starts, and it stays as it is when the shell gives no full path.
    ///
    /// # Errors
    ///
    /// As for [`Self::run`].
    pub async fn run_with_workdir(
        &self,
        command: &str,
        timeout: Option<Duration>,
        probe: Option<&str>,
        workdir: &mut Option<String>,
    ) -> Result<ShellResult, ShellError> {
        let (_turn, live) = self.turn().await?;
        let started = Instant::now();
        let probe = probe.unwrap_or(match live.dialect {
            Dialect::PowerShell => {
                "$ExecutionContext.SessionState.Path.CurrentFileSystemLocation.ProviderPath"
            }
            // In a shell of its own `pwd -P` does not change `$PWD`.
            Dialect::Posix | Dialect::Zsh => "(command pwd -P)",
        });
        let answer = Job {
            limits: OutputLimits {
                stdout: self.options.probe_limit,
                ..self.options.limits
            },
            late_errors: false,
            ..self.command(probe, timeout)
        };
        let answer = self.job(&live, answer).await?;
        let mut path = answer.stdout.trim_matches(['\r', '\n']);
        // PowerShell writes these controls for a terminal around each command, also without one.
        while let Some(rest) = path
            .strip_prefix("\u{1b}[?1h")
            .or(path.strip_prefix("\u{1b}[?1l"))
        {
            path = rest;
        }
        if answer.exit_code == 0
            && !answer.timed_out
            && !answer.truncated
            && !path.contains('\n')
            && Path::new(path).is_absolute()
        {
            *workdir = Some(path.to_owned());
        }
        let left = timeout.map(|time| time.saturating_sub(started.elapsed()));
        let timed_out = answer.timed_out || (live.is_running() && left == Some(Duration::ZERO));
        if timed_out || !live.is_running() {
            return Ok(ShellResult {
                stdout: String::new(),
                stderr: String::new(),
                exit_code: if timed_out {
                    TIMED_OUT
                } else {
                    answer.exit_code
                },
                duration: started.elapsed(),
                truncated: !timed_out && answer.truncated,
                timed_out,
            });
        }
        self.job(&live, self.command(command, left)).await
    }

    fn command<'a>(&self, command: &'a str, timeout: Option<Duration>) -> Job<'a> {
        Job {
            command,
            timeout,
            limits: self.options.limits,
            late_errors: true,
        }
    }

    /// Waits for the earlier commands and gives the running shell.
    async fn turn(&self) -> Result<(tokio::sync::MutexGuard<'_, ()>, Arc<Live>), ShellError> {
        let closed = || {
            let text = "ShellSession is not running; it was closed while the command waited";
            ShellError::Session(text.to_owned())
        };
        let closes = self.closes.load(Ordering::Acquire);
        let turn = self.turn.lock().await;
        if closes != self.closes.load(Ordering::Acquire) {
            return Err(closed());
        }
        let live = self.running().await?;
        if closes != self.closes.load(Ordering::Acquire) {
            self.close_live(&live).await;
            return Err(closed());
        }
        Ok((turn, live))
    }

    async fn running(&self) -> Result<Arc<Live>, ShellError> {
        let mut slot = self.live.lock().await;
        if let Some(live) = &*slot
            && live.is_running()
        {
            return Ok(Arc::clone(live));
        }
        if let Some(old) = slot.take() {
            // The shell ended, but programs in its background can still run.
            old.close().await;
        }
        let options = &self.options;
        let command = program(
            &self.shell,
            options.workdir.as_ref(),
            options.variables.as_ref(),
        )?;
        let mut live = if is_powershell(&self.shell) {
            let live = Live::start(command, Dialect::PowerShell)?;
            let first = format!("{POWERSHELL_UTF8} $ErrorActionPreference = 'Stop'\n");
            live.write(&first).await?;
            live
        } else {
            Live::start(command, Dialect::Posix)?
        };
        if live.dialect == Dialect::Posix {
            live.dialect = self.posix_dialect(&live).await?;
        }
        let live = Arc::new(live);
        *slot = Some(Arc::clone(&live));
        Ok(live)
    }

    /// Asks a new shell whether it is zsh.
    async fn posix_dialect(&self, live: &Live) -> Result<Dialect, ShellError> {
        let marker = marker();
        live.output
            .begin(CommandOutput::new(&marker, self.options.limits));
        let answer = async {
            live.write(&dialect_script(&marker)).await?;
            live.output.answer(u64::MAX).await
        };
        let problem = match timeout(DIALECT_TIME, answer).await {
            Ok(Ok(Answer::ExitCode(0))) => None,
            Ok(Ok(Answer::ExitCode(1))) => {
                live.output.end()?;
                return Ok(Dialect::Zsh);
            }
            Ok(Ok(answer)) => Some(format!("shell type probe gave {answer:?}")),
            Ok(Err(error)) => Some(error.to_string()),
            Err(_) => Some("no answer in time".to_owned()),
        };
        let Some(problem) = problem else {
            live.output.end()?;
            return Ok(Dialect::Posix);
        };
        live.process.kill(GRACE).await;
        sleep(LATE_ERRORS).await;
        let mut text = format!("could not detect the persistent shell type: {problem}");
        // A program that is no shell says here what it does not understand.
        if let Ok(Some(output)) = live.output.end() {
            let errors = output.stderr().format().0;
            let errors = errors.split_whitespace().collect::<Vec<_>>().join(" ");
            let skipped = errors.chars().count().saturating_sub(DIALECT_ERROR_LETTERS);
            let errors: String = errors.chars().skip(skipped).collect();
            if !errors.is_empty() {
                text = format!("{text}; shell stderr: {errors}");
            }
        }
        Err(ShellError::Session(text))
    }

    async fn job(&self, live: &Arc<Live>, job: Job<'_>) -> Result<ShellResult, ShellError> {
        let mut guard = CloseOnDrop {
            live: Some(live),
            has_dropped: &self.has_dropped,
        };
        let result = self.finish(live, job).await;
        if result.is_err() {
            self.close_live(live).await;
        }
        guard.live = None;
        result
    }

    async fn finish(&self, live: &Arc<Live>, job: Job<'_>) -> Result<ShellResult, ShellError> {
        let started = Instant::now();
        let marker = marker();
        let limit = HARD_LIMIT.saturating_mul(job.limits.stdout as u64);
        live.output.begin(CommandOutput::new(&marker, job.limits));
        let answer = async {
            live.write(&command_script(live.dialect, job.command, &marker))
                .await?;
            live.output.answer(limit).await
        };
        let answer = within(job.timeout, answer).await;
        let timed_out = answer.is_none();
        let mut too_long = false;
        let exit_code = match answer {
            Some(Ok(Answer::ExitCode(code))) => code,
            Some(Ok(Answer::TooLong)) => {
                too_long = true;
                live.process.interrupt();
                self.close_live(live).await;
                -1
            }
            Some(Err(error)) => return Err(error),
            None => {
                live.process.interrupt();
                let answer = timeout(GRACE, live.output.answer(limit)).await;
                let code = match answer {
                    Ok(Ok(Answer::ExitCode(code))) => Some(code),
                    _ => None,
                };
                if code.is_none() || self.options.close_after_timeout {
                    self.close_live(live).await;
                }
                code.unwrap_or(TIMED_OUT)
            }
        };
        // A shell can answer and then still end from the signal. The next command must see that.
        if job.late_errors || timed_out {
            sleep(LATE_ERRORS).await;
        }
        let Some(output) = live.output.end()? else {
            let text = "the output of the command is gone";
            return Err(ShellError::Session(text.to_owned()));
        };
        let (stdout, stdout_cut) = output.stdout().format();
        let (stderr, stderr_cut) = output.stderr().format();
        Ok(ShellResult {
            stdout,
            stderr,
            exit_code,
            duration: started.elapsed(),
            truncated: too_long || stdout_cut || stderr_cut,
            timed_out,
        })
    }

    /// Closes this shell. Another one that started since then stays.
    async fn close_live(&self, live: &Arc<Live>) {
        let mut slot = self.live.lock().await;
        if slot.as_ref().is_some_and(|slot| Arc::ptr_eq(slot, live)) {
            slot.take();
        }
        live.close().await;
    }
}

/// A text that no command can know before it runs.
fn marker() -> String {
    format!("__AF_END_{}__", Uuid::new_v4().simple())
}

/// Nobody reads the end of a command whose future is gone, so the shell cannot go on.
struct CloseOnDrop<'a> {
    live: Option<&'a Arc<Live>>,
    has_dropped: &'a AtomicBool,
}

impl Drop for CloseOnDrop<'_> {
    fn drop(&mut self) {
        if let Some(live) = self.live {
            self.has_dropped.store(true, Ordering::Release);
            live.close_now();
        }
    }
}

struct CountOnDrop<'a>(&'a AtomicU64);

impl Drop for CountOnDrop<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}
