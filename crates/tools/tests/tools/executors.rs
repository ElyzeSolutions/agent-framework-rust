//! Shells that only say what a test wants.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::{BoxFuture, ContextProvider, Instructions, Turn};
use agent_framework_tools::shell::{
    ShellEnvironmentOptions, ShellEnvironmentProvider, ShellError, ShellExecutor, ShellFamily,
    ShellResult,
};

type Answer = Result<ShellResult, ShellError>;
type Answers = dyn FnMut(&str) -> Answer + Send;

/// Gives each command to a function.
pub struct Scripted {
    answers: Mutex<Box<Answers>>,
    commands: Mutex<Vec<String>>,
}

impl Scripted {
    pub fn new(answers: impl FnMut(&str) -> Answer + Send + 'static) -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(Box::new(answers)),
            commands: Mutex::default(),
        })
    }

    /// All commands so far.
    pub fn commands(&self) -> Vec<String> {
        self.commands.lock().unwrap().clone()
    }
}

impl ShellExecutor for Scripted {
    fn start(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async { Ok(()) })
    }

    fn close(&self) -> BoxFuture<'_, Result<(), ShellError>> {
        Box::pin(async { Ok(()) })
    }

    fn run<'a>(&'a self, command: &'a str, _: Option<Duration>) -> BoxFuture<'a, Answer> {
        self.commands.lock().unwrap().push(command.to_owned());
        let answer = (self.answers.lock().unwrap())(command);
        Box::pin(async { answer })
    }
}

pub fn said(stdout: &str, stderr: &str) -> ShellResult {
    ShellResult {
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
        ..ended(0)
    }
}

pub fn ended(exit_code: i32) -> ShellResult {
    ShellResult {
        stdout: String::new(),
        stderr: String::new(),
        exit_code,
        duration: Duration::from_millis(1),
        truncated: false,
        timed_out: false,
    }
}

/// Asks a POSIX shell for these programs.
pub fn asking(tools: &[&str]) -> ShellEnvironmentOptions {
    ShellEnvironmentOptions {
        tools: tools.iter().map(|&tool| tool.to_owned()).collect(),
        family: Some(ShellFamily::Posix),
        ..ShellEnvironmentOptions::default()
    }
}

/// The instructions that the provider adds to a run.
pub async fn instructions(
    provider: &ShellEnvironmentProvider,
) -> agent_framework_core::types::Result<String> {
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await?;
    let [instructions] = turn.instructions.as_slice() else {
        panic!("not one text");
    };
    match instructions {
        Instructions::Text(text) => Ok(text.clone()),
        Instructions::Parts(_) => panic!("parts"),
    }
}
