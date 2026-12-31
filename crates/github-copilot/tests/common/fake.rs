//! A GitHub Copilot program that is not there. It speaks the protocol over pipes in memory, and it writes down what it gets.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Environment};
use agent_framework_github_copilot::copilot_sdk::{Client, ClientMode};
use agent_framework_github_copilot::{
    GitHubCopilotAgent, GitHubCopilotAgentBuilder, Launcher, Program, ProgramCommand,
    ProgramOptions, RunningProgram,
};
use serde_json::Value;
use tokio::io::{DuplexStream, duplex, split};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::AbortHandle;

use super::place::{Place, listen, speak};

/// One thing that Copilot does for a prompt.
#[derive(Clone)]
pub enum Step {
    /// It says something. A question waits for its answer.
    Say(Value),
    /// It says something, and it does not wait.
    Post(Value),
    /// It waits for the answer to a question that it asked before.
    Until(String),
    /// It says that it works on the prompt now. Without this step, it says so first.
    Echo,
    /// It calls the hook before a tool, and it waits.
    Hook(&'static str, Value),
    /// It waits for the test.
    Wait(Arc<Notify>),
    /// It ends in the middle.
    End,
    /// Bytes that can be anything.
    Raw(Vec<u8>),
}

impl From<Value> for Step {
    fn from(event: Value) -> Self {
        Self::Say(event)
    }
}

/// What the program answers and does.
pub struct Script {
    pub version: Value,
    pub turns: VecDeque<Vec<Step>>,
    /// Requests that fail, with the text of the error.
    pub failures: HashMap<&'static str, String>,
    /// Requests without an answer.
    pub silent: Vec<&'static str>,
    pub gives_ids: bool,
}

#[derive(Default)]
pub struct Seen {
    pub commands: Vec<ProgramCommand>,
    pub requests: Vec<(String, Value)>,
    /// The answers to our questions, by the id of the question.
    pub answers: Vec<(String, Value)>,
    pub asked_to_end: usize,
    pub living: usize,
}

pub struct Inner {
    pub script: Script,
    pub seen: Seen,
    /// It counts everything that happens, so that a test can wait for it.
    pub news: watch::Sender<usize>,
}

#[derive(Clone)]
pub struct FakeCopilot(Arc<Mutex<Inner>>);

impl FakeCopilot {
    /// Each prompt takes the next turn. A prompt without a turn gets an empty answer.
    pub fn new<T: IntoIterator<Item = S>, S: Into<Step>>(
        turns: impl IntoIterator<Item = T>,
    ) -> Self {
        let turns = turns.into_iter();
        let turns = turns.map(|turn| turn.into_iter().map(Into::into).collect());
        Self(Arc::new(Mutex::new(Inner {
            script: Script {
                version: "1.0.113".into(),
                turns: turns.collect(),
                failures: HashMap::new(),
                silent: Vec::new(),
                gives_ids: true,
            },
            seen: Seen::default(),
            news: watch::Sender::new(0),
        })))
    }

    /// Answers one prompt with these events.
    pub fn saying<S: Into<Step>>(steps: impl IntoIterator<Item = S>) -> Self {
        Self::new([steps])
    }

    /// Answers each prompt with "Test response".
    pub fn usual() -> Self {
        Self::new((0..5).map(|_| [super::message("Test response"), super::idle()]))
    }

    pub fn version(self, version: impl Into<Value>) -> Self {
        self.lock().script.version = version.into();
        self
    }

    pub fn failing(self, method: &'static str, text: &str) -> Self {
        self.lock().script.failures.insert(method, text.to_owned());
        self
    }

    /// From now on this request works again.
    pub fn repair(&self, method: &str) {
        self.lock().script.failures.remove(method);
    }

    pub fn silent(self, method: &'static str) -> Self {
        self.lock().script.silent.push(method);
        self
    }

    /// An old program that gives its messages no id.
    pub fn without_ids(self) -> Self {
        self.lock().script.gives_ids = false;
        self
    }

    /// The settings of an agent that starts this program, and that sees no variable of the process.
    pub fn builder(&self) -> GitHubCopilotAgentBuilder {
        let builder = GitHubCopilotAgent::builder().environment(Environment::empty());
        builder.launcher(self.clone()).program(program())
    }

    pub fn agent(&self) -> GitHubCopilotAgent {
        self.builder().build().unwrap()
    }

    /// A client that the caller made, in this folder.
    pub fn client(&self, folder: impl Into<PathBuf>) -> Client {
        let Program { output, input, .. } = self.start(None);
        Client::from_streams(ClientMode::CodingAgent, output, input, folder.into()).unwrap()
    }

    /// The command of each start.
    pub fn commands(&self) -> Vec<ProgramCommand> {
        self.lock().seen.commands.clone()
    }

    /// The parameters of these requests.
    pub fn sent(&self, method: &str) -> Vec<Value> {
        let inner = self.lock();
        let requests = inner
            .seen
            .requests
            .iter()
            .filter(|(name, _)| name == method);
        requests.map(|(_, params)| params.clone()).collect()
    }

    /// The options of the only new conversation.
    pub fn created(&self) -> Value {
        only(self.sent("session.create"))
    }

    /// The options of the only conversation that goes on.
    pub fn resumed(&self) -> Value {
        only(self.sent("session.resume"))
    }

    pub fn prompts(&self) -> Vec<String> {
        let sent = self.sent("session.send").into_iter();
        sent.map(|params| params["prompt"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The answer to the question with this id.
    pub fn answer(&self, id: &str) -> Value {
        self.answers(id).pop().expect("no answer")
    }

    pub fn answers(&self, id: &str) -> Vec<Value> {
        let inner = self.lock();
        let answers = inner.seen.answers.iter().filter(|(known, _)| known == id);
        answers.map(|(_, answer)| answer.clone()).collect()
    }

    /// The programs that did not end.
    pub fn living(&self) -> usize {
        self.lock().seen.living
    }

    /// How many programs did not end before somebody asked them to.
    pub fn asked_to_end(&self) -> usize {
        self.lock().seen.asked_to_end
    }

    /// Waits until the program has seen or done this.
    pub async fn until(&self, is_done: impl Fn(&Self) -> bool) {
        let mut news = self.lock().news.subscribe();
        agent_framework_testkit::in_time(async {
            while !is_done(self) {
                news.changed().await.unwrap();
            }
        })
        .await;
    }

    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    pub fn note(&self, change: impl FnOnce(&mut Inner)) {
        let mut inner = self.lock();
        change(&mut inner);
        inner.news.send_modify(|count| *count += 1);
    }

    fn start(&self, command: Option<ProgramCommand>) -> Program {
        self.note(|inner| {
            inner.seen.commands.extend(command);
            inner.seen.living += 1;
        });
        let (ours, theirs) = duplex(1024);
        let (output, input) = split(theirs);
        let (ended, end) = watch::channel(false);
        let life = Life(self.clone(), ended);
        let fake = self.clone();
        let work = tokio::spawn(async move {
            let _life = life;
            fake.play(ours).await;
        });
        Program {
            output: Box::new(output),
            input: Box::new(input),
            running: Box::new(FakeProgram {
                fake: self.clone(),
                end,
                work: work.abort_handle(),
            }),
        }
    }

    async fn play(&self, pipe: DuplexStream) {
        let (read, write) = split(pipe);
        let (out, lines) = mpsc::unbounded_channel();
        let place = Arc::new(Place {
            fake: self.clone(),
            out,
            waiting: Mutex::default(),
        });
        tokio::select! {
            () = listen(&place, read) => {}
            () = speak(write, lines) => {}
        }
    }
}

fn only(mut all: Vec<Value>) -> Value {
    assert_eq!(all.len(), 1);
    all.remove(0)
}

/// Settings that need no program on this computer.
pub fn program() -> ProgramOptions {
    ProgramOptions {
        cli_path: Some("/fake/copilot".into()),
        ..ProgramOptions::default()
    }
}

impl Launcher for FakeCopilot {
    fn launch(&self, command: ProgramCommand) -> BoxFuture<'_, Result<Program>> {
        let failure = self.lock().script.failures.get("launch").cloned();
        let result = match failure {
            Some(text) => Err(Error::new(ErrorKind::Agent, text)),
            None => Ok(self.start(Some(command))),
        };
        Box::pin(std::future::ready(result))
    }
}

/// Counts a program until its end.
struct Life(FakeCopilot, watch::Sender<bool>);

impl Drop for Life {
    fn drop(&mut self) {
        self.0.note(|inner| inner.seen.living -= 1);
        self.1.send_replace(true);
    }
}

struct FakeProgram {
    fake: FakeCopilot,
    end: watch::Receiver<bool>,
    work: AbortHandle,
}

impl RunningProgram for FakeProgram {
    fn wait(&mut self) -> BoxFuture<'_, Option<i32>> {
        Box::pin(async {
            let _ = self.end.wait_for(|is_over| *is_over).await;
            Some(0)
        })
    }

    fn terminate(&mut self) {
        self.fake.note(|inner| inner.seen.asked_to_end += 1);
        self.work.abort();
    }

    fn kill(&mut self) {
        self.work.abort();
    }
}

impl Drop for FakeProgram {
    fn drop(&mut self) {
        // A client of the caller has no program to look after.
        if !self.fake.lock().seen.commands.is_empty() {
            self.work.abort();
        }
    }
}
