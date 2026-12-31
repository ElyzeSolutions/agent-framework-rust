//! The same long conversation with Python and with Rust: time and memory.
//!
//! Each framework talks in a process of its own, and the model server is in the process that measures. The conversation does not
//! write its results down, so the numbers are about the framework and not about the record.

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use agent_framework_core::{AgentExt as _, Session};
use futures_util::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::runtime::Builder;
use versus::{Mode, ModelServer, Scenario, Script};

use crate::conversation::tell_server;
use crate::tools::ToolLog;
use crate::{Failure, agent, input};

/// What one process used for the conversation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Used {
    /// The time from the first question to the last answer, with the time of the model server.
    pub seconds: f64,
    /// The time on a processor, with the start of the program. Only Linux says it.
    pub cpu_seconds: Option<f64>,
    /// The most memory of the process at one time, in MB. Only Linux says it.
    pub peak_mb: Option<f64>,
}

/// A conversation: in each turn the model calls a tool, gets its result and writes some sentences.
///
/// The history is in the session, so each request has all turns before it.
#[must_use]
pub fn long_conversation(turns: usize) -> Value {
    let words =
        "It is sunny in this city today, and the wind is weak. Take a hat with you. ".repeat(4);
    let words: Vec<&str> = words.split_inclusive(' ').collect();
    let turn = |number: usize| {
        json!({
            "input": format!("What is the weather in city {number}?"),
            "model": [
                {"items": [{"call": {"name": "get_weather", "arguments": {"city": format!("City {number}")}}}]},
                {"items": [{"text": words}]}
            ]
        })
    };
    json!({
        "why": "A long conversation, to compare time and memory.",
        "agent": {
            "instructions": "Answer in a few sentences.",
            "history": "memory",
            "tools": [{
                "name": "get_weather",
                "description": "Gets the weather of a city.",
                "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]},
                "result": {"value": "Sunny, 21 degrees, wind 4 km/h from the west. ".repeat(6)}
            }]
        },
        "turns": (0..turns).map(turn).collect::<Vec<_>>()
    })
}

/// Lets a program talk to a new model server. It gets the scenario on stdin and answers with [`Used`] on stdout.
///
/// # Errors
///
/// The program does not start or fails, or its requests do not follow the script.
pub fn measure(program: &mut Command, scenario: &Value, mode: Mode) -> Result<Used, String> {
    let script: Scenario = read(scenario.clone())?;
    let server = ModelServer::start(Script::of(&script)).map_err(text)?;
    let program = program.args([mode.name(), &server.url()]);
    let started = program.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
    let mut child = started.map_err(text)?;
    if let Some(mut input) = child.stdin.take() {
        // A program that ended early says why with its exit code.
        drop(input.write_all(scenario.to_string().as_bytes()));
    }
    let output = child.wait_with_output().map_err(text)?;
    if !output.status.success() {
        return Err(format!("the program ended with {}", output.status));
    }
    let (_, problems) = server.finish();
    if !problems.is_empty() {
        return Err(problems.join("\n"));
    }
    serde_json::from_slice(&output.stdout).map_err(text)
}

/// The program that talks with Python. It needs `uv`.
#[must_use]
pub fn python(versus: &Path) -> Command {
    let mut command = Command::new("uv");
    command
        .args(["run", "--locked", "--directory"])
        .arg(versus.join("python"))
        .args(["python", "-m", "versus_python.speed"]);
    command
}

/// Talks with this framework in this process.
///
/// # Errors
///
/// A run fails, or the scenario is wrong.
pub fn talk(scenario: Value, mode: Mode, url: &str) -> Result<Used, String> {
    let scenario: Scenario = read(scenario)?;
    let runtime = Builder::new_current_thread().enable_all().build();
    let seconds = runtime.map_err(text)?.block_on(async {
        let agent = agent::build(&scenario.agent, url, &ToolLog::default())?;
        let session = Session::new();
        let start = Instant::now();
        for (number, turn) in scenario.turns.iter().enumerate() {
            tell_server(url, number).map_err(text)?;
            let run = agent.run(input::messages(turn, &[])?).session(&session);
            let answer = match mode {
                Mode::Whole => run.await,
                Mode::Stream => {
                    let mut stream = run.stream();
                    while let Some(update) = stream.next().await {
                        update.map_err(text)?;
                    }
                    stream.finish().await
                }
            };
            if answer.map_err(text)?.text().is_empty() {
                return Err(format!("turn {number} has no text"));
            }
        }
        Ok(start.elapsed().as_secs_f64())
    })?;
    Ok(Used {
        seconds,
        cpu_seconds: cpu_seconds(),
        peak_mb: peak_mb(),
    })
}

/// The file of Linux counts in hundredths of a second.
fn cpu_seconds() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The name of the program can have spaces, and it ends with the last bracket.
    let (_, fields) = stat.rsplit_once(')')?;
    let mut times = fields.split_whitespace().skip(11);
    let user: f64 = times.next()?.parse().ok()?;
    let system: f64 = times.next()?.parse().ok()?;
    Some((user + system) / 100.0)
}

fn peak_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?;
    let kilobytes: f64 = line.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kilobytes / 1024.0)
}

fn read(json: Value) -> Result<Scenario, Failure> {
    serde_json::from_value(json).map_err(text)
}

fn text(error: impl std::fmt::Display) -> Failure {
    error.to_string()
}
