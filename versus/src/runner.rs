//! The frameworks under test.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread::spawn;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::outcome::TurnOutcome;
use crate::scenario::Mode;
use crate::store::LoadedScenario;
use crate::{Error, Result};

/// The longest time for one scenario in one mode.
const TIME_LIMIT: Duration = Duration::from_secs(60);

/// A framework that can play a scenario.
///
/// The Rust framework gets its place here: a type that builds the agent of the scenario and plays the turns. It tells the
/// server about each turn with [`ModelServer::begin_turn`](crate::ModelServer::begin_turn) or with
/// `POST <url>/versus/turn/<number>`, and it leaves [`TurnOutcome::requests`] empty.
pub trait Runner {
    /// Plays all turns against the model server at `url`.
    ///
    /// # Errors
    ///
    /// Fails when the runner itself does not work. An error of the framework is a part of the [`TurnOutcome`].
    fn run(&mut self, scenario: &LoadedScenario, mode: Mode, url: &str)
    -> Result<Vec<TurnOutcome>>;
}

/// A runner in another process. It reads one JSON object per line and answers with one JSON object per line.
#[derive(Debug)]
pub struct Program {
    name: String,
    child: Child,
    input: ChildStdin,
    lines: Receiver<std::io::Result<String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Reply {
    turns: Vec<TurnOutcome>,
    problems: Vec<String>,
    failed: Option<String>,
}

impl Program {
    /// Starts a program.
    ///
    /// # Errors
    ///
    /// Fails when the program does not start.
    pub fn start(command: &mut Command) -> Result<Self> {
        let name = command.get_program().to_string_lossy().into_owned();
        let failed = |reason: String| Error::Runner {
            program: name.clone(),
            reason,
        };
        let started = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
        let mut child = started.map_err(|error| failed(error.to_string()))?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(failed("it has no input or output".to_owned()));
        };
        let (sender, lines) = channel();
        spawn(move || {
            for line in BufReader::new(output).lines() {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            name,
            child,
            input,
            lines,
        })
    }

    /// Starts the Python framework from the folder `python` of this package.
    ///
    /// # Errors
    ///
    /// Fails when `uv` does not start.
    pub fn python(package: &Path) -> Result<Self> {
        let mut command = Command::new("uv");
        command
            .args(["run", "--locked", "--directory"])
            .arg(package.join("python"));
        Self::start(command.args(["python", "-m", "versus_python"]))
    }

    /// Checks events and answers of the model server with the types of the real client. Returns the problems.
    ///
    /// # Errors
    ///
    /// Fails when the program does not answer.
    pub fn check(&mut self, sent: &[Value]) -> Result<Vec<String>> {
        Ok(self.ask(&json!({"check": sent}))?.problems)
    }

    fn ask(&mut self, question: &Value) -> Result<Reply> {
        writeln!(self.input, "{question}").map_err(|error| self.failed(error.to_string()))?;
        let line = match self.lines.recv_timeout(TIME_LIMIT) {
            Ok(line) => line.map_err(|error| self.failed(error.to_string()))?,
            Err(error) => return Err(self.failed(format!("no answer: {error}"))),
        };
        let reply: Reply = serde_json::from_str(&line)
            .map_err(|error| self.failed(format!("{error} in {line}")))?;
        match reply.failed {
            Some(reason) => Err(self.failed(reason)),
            None => Ok(reply),
        }
    }

    fn failed(&self, reason: String) -> Error {
        Error::Runner {
            program: self.name.clone(),
            reason,
        }
    }
}

impl Runner for Program {
    fn run(
        &mut self,
        scenario: &LoadedScenario,
        mode: Mode,
        url: &str,
    ) -> Result<Vec<TurnOutcome>> {
        let question = json!({"run": {"scenario": scenario.json, "mode": mode.name(), "url": url}});
        Ok(self.ask(&question)?.turns)
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // The program may wait for a next line or hang. It has no state to save.
        drop(self.child.kill());
        drop(self.child.wait());
    }
}
