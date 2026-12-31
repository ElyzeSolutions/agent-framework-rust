//! What a running shell writes, from its pipes to the command that waits for it.

use std::io;
use std::pin::pin;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::Notify;
use tokio::time::timeout_at;

use super::output::CommandOutput;
use crate::shell::ShellError;
use crate::shell::capture::CHUNK;

/// One of the two outputs of a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// The normal output.
    Stdout,
    /// The error output.
    Stderr,
}

/// The outputs of a shell that runs all the time. Its readers never stop, so the shell never waits for a full pipe. What comes in while
/// no command runs goes away.
#[derive(Debug, Default)]
pub struct SessionOutput {
    state: Mutex<State>,
    changed: Notify,
}

#[derive(Debug, Default)]
struct State {
    command: Option<CommandOutput>,
    error: Option<String>,
    closed: bool,
}

/// How a command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    ExitCode(i32),
    /// It wrote too much, and its end did not come.
    TooLong,
}

impl SessionOutput {
    /// Reads a stream until it ends. An error is kept for the command that runs or comes next.
    pub async fn read(&self, stream: impl AsyncRead, from: Stream) {
        let end = self.read_all(stream, from).await;
        {
            let mut state = self.state();
            if let Err(error) = end {
                state.error = Some(error);
            } else if from == Stream::Stdout {
                state.closed = true;
            }
        }
        self.changed.notify_one();
    }

    async fn read_all(&self, stream: impl AsyncRead, from: Stream) -> Result<(), String> {
        let mut stream = pin!(stream);
        let mut chunk = vec![0; CHUNK];
        loop {
            let read: io::Result<usize> = stream.read(&mut chunk).await;
            let length = read.map_err(|error| error.to_string())?;
            if length == 0 {
                return Ok(());
            }
            let bytes = chunk.get(..length).unwrap_or_default();
            if let Some(command) = &mut self.state().command {
                match from {
                    Stream::Stdout => {
                        let result = command.read_stdout(bytes);
                        result.map_err(|error| error.to_string())?;
                    }
                    Stream::Stderr => command.read_stderr(bytes),
                }
            }
            if from == Stream::Stdout {
                self.changed.notify_one();
            }
        }
    }

    /// Says that the readers stop. Without it a command could wait for ever for an end that nobody reads.
    pub(super) fn stop(&self) {
        self.state().closed = true;
        self.changed.notify_one();
    }

    /// From now on everything belongs to this command.
    pub fn begin(&self, command: CommandOutput) {
        self.state().command = Some(command);
    }

    /// Ends the command and gives what came in for it.
    ///
    /// # Errors
    ///
    /// An output of the shell cannot be read.
    pub fn end(&self) -> Result<Option<CommandOutput>, ShellError> {
        let mut state = self.state();
        let command = state.command.take();
        state.check()?;
        Ok(command.map(|mut command| {
            command.finish();
            command
        }))
    }

    /// How many bytes the running command wrote to its normal output, or `None` when no command runs.
    #[must_use]
    pub fn stdout_bytes(&self) -> Option<u64> {
        let state = self.state();
        state.command.as_ref().map(CommandOutput::stdout_bytes)
    }

    /// Waits for the end of the running command. Only one caller can wait.
    pub(super) async fn answer(&self, limit: u64) -> Result<Answer, ShellError> {
        loop {
            let until = {
                let mut state = self.state();
                if let Some(answer) = state.answer(limit)? {
                    return Ok(answer);
                }
                let command = state.command.as_ref();
                command.and_then(CommandOutput::status_until)
            };
            let changed = self.changed.notified();
            match until {
                // The loop looks again in both cases.
                Some(until) => drop(timeout_at(until.into(), changed).await),
                None => changed.await,
            }
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn check(&self) -> Result<(), ShellError> {
        match &self.error {
            Some(error) => Err(ShellError::Session(format!(
                "failed to read persistent shell output: {error}"
            ))),
            None => Ok(()),
        }
    }

    fn answer(&mut self, limit: u64) -> Result<Option<Answer>, ShellError> {
        self.check()?;
        let Some(command) = &mut self.command else {
            let text = "no command runs in the shell";
            return Err(ShellError::Session(text.to_owned()));
        };
        if let Some(until) = command.status_until() {
            if command.exit_code().is_none() && (self.closed || std::time::Instant::now() >= until)
            {
                command.finish();
            }
            return Ok(command.exit_code().map(Answer::ExitCode));
        }
        if self.closed {
            let text = "shell closed stdout before emitting sentinel";
            return Err(ShellError::Session(text.to_owned()));
        }
        Ok((command.stdout_bytes() > limit).then_some(Answer::TooLong))
    }
}
