//! Starts a program, gives it a plan and a model server, and reads what it used.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use serde::Deserialize as _;
use serde_json::json;
use versus::{Answer, Answers, EndlessServer};

use super::{Plan, Used};

/// A framework under test.
#[derive(Debug, Clone)]
pub struct Framework {
    /// The name in the table.
    pub name: &'static str,
    /// The program without its words: it gets the address of the model server and then reads the plan.
    program: PathBuf,
    words: Vec<String>,
    folder: Option<PathBuf>,
}

/// What a program used for a plan.
#[derive(Debug, Clone, Copy)]
pub struct Measured {
    /// What the program says.
    pub used: Used,
    /// The time from the start of the program to its answer, with everything.
    pub whole_seconds: f64,
    /// The time that the model server needed for each run.
    pub server_seconds: f64,
    /// The number of requests to the model in each run.
    pub requests: f64,
}

impl Measured {
    fn per_run(&self, seconds: f64) -> f64 {
        seconds / u32::try_from(self.used.runs.max(1)).map_or(f64::MAX, f64::from)
    }

    /// The processor time for each run.
    #[must_use]
    pub fn cpu(&self) -> f64 {
        self.per_run(self.used.cpu_seconds)
    }

    /// The time for each run, without the time that the model server needs to make its answer.
    #[must_use]
    pub fn time(&self) -> f64 {
        (self.per_run(self.used.seconds) - self.server_seconds).max(0.0)
    }

    /// The runs in one second, with the model server.
    #[must_use]
    pub fn runs_per_second(&self) -> f64 {
        1.0 / self.per_run(self.used.seconds)
    }
}

/// This program as the one that is measured.
///
/// # Errors
///
/// The system does not know the file of this program.
pub fn rust() -> Result<Framework, String> {
    Ok(Framework::of(std::env::current_exe().map_err(text)?))
}

/// The Python framework. `uv` prepares it, but it is not a part of the measured process.
///
/// # Errors
///
/// `uv` is missing or fails.
pub fn python(versus: &Path) -> Result<Framework, String> {
    let folder = versus.join("python");
    let mut uv = Command::new("uv");
    uv.args(["run", "--locked", "--directory"]).arg(&folder);
    uv.args(["python", "-c", "import sys; print(sys.executable)"]);
    let output = uv.output().map_err(|error| format!("uv: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let program = String::from_utf8(output.stdout).map_err(text)?;
    Ok(Framework {
        name: "Python",
        program: program.trim().into(),
        words: vec!["-m".to_owned(), "versus_python.speed".to_owned()],
        folder: Some(folder),
    })
}

impl Framework {
    /// A program of this package at another place.
    #[must_use]
    pub fn of(program: PathBuf) -> Self {
        Self {
            name: "Rust",
            program,
            words: vec!["work".to_owned()],
            folder: None,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.words);
        if let Some(folder) = &self.folder {
            command.current_dir(folder);
        }
        command
    }
}

/// Lets a program do the work of a plan.
///
/// # Errors
///
/// The program does not start or fails.
pub fn measure(program: &Framework, plan: &Plan) -> Result<Measured, String> {
    let answers = plan.answers.iter().map(Answer::deserialize);
    let summary = json!({"items": [{"text": "They spoke about the weather in many cities."}]});
    let summary = Answer::deserialize(&summary).map_err(text)?;
    let server = EndlessServer::start(Answers {
        run: answers.collect::<Result<_, _>>().map_err(text)?,
        summary: Some(("test-summary-model".to_owned(), summary)),
    });
    let server = server.map_err(text)?;
    let json = serde_json::to_vec(plan).map_err(text)?;
    let start = Instant::now();
    let mut command = program.command();
    command.arg(server.url());
    let started = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
    let mut child = started.map_err(text)?;
    if let Some(mut input) = child.stdin.take() {
        // A program that ended early says why with its exit code.
        drop(input.write_all(&json));
    }
    let mut line = String::new();
    if let Some(output) = child.stdout.take() {
        BufReader::new(output).read_line(&mut line).map_err(text)?;
    }
    let whole_seconds = start.elapsed().as_secs_f64();
    let status = child.wait().map_err(text)?;
    if !status.success() {
        return Err(format!("{}, {}: {status}", program.name, plan.name));
    }
    let used: Used = serde_json::from_str(&line).map_err(text)?;
    let served = server.served();
    let mut measured = Measured {
        used,
        whole_seconds,
        server_seconds: 0.0,
        requests: 0.0,
    };
    measured.server_seconds = measured.per_run(served.time.as_secs_f64());
    measured.requests =
        measured.per_run(u32::try_from(served.requests).map_or(f64::MAX, f64::from));
    Ok(measured)
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
