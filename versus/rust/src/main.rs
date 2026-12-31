//! The runner as a program.
//!
//! Without words it reads one JSON object for each line on stdin and answers on stdout, as `versus/README.md` says. `check [FILTER]`
//! compares all scenarios with Python and shows the table. `accept [FILTER]` saves the differences of today as the accepted ones.
//! `speed [python] [growth] [FILTER]` measures the time and the memory of this framework, and of Python with this word. `growth` shows
//! how the time of a run grows with the length of the conversation.

use std::env::args;
use std::io::{Result, Write, stderr, stdin, stdout};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use nix::sys::resource::{Resource, getrlimit, setrlimit};
use serde::Deserialize;
use serde_json::{Value, json, to_value};
use versus::{Mode, Scenario};
use versus_rust::judge::Judge;
use versus_rust::speed;

#[derive(Deserialize)]
struct Question {
    run: Run,
}

#[derive(Deserialize)]
struct Run {
    scenario: Scenario,
    mode: Mode,
    url: String,
}

fn main() -> Result<ExitCode> {
    let words: Vec<String> = args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] => serve(),
        ["check"] => report(check("")),
        ["check", filter] => report(check(filter)),
        ["accept"] => report(judge().and_then(|judge| judge.accept(""))),
        ["accept", filter] => report(judge().and_then(|judge| judge.accept(filter))),
        ["speed", words @ ..] => report(compare_speed(words)),
        // The process that `speed` measures.
        ["work", url] => report(work(url)),
        _ => report(Err(
            "usage: versus-rust [check [FILTER] | accept [FILTER] | speed [python] [growth] [FILTER]]"
                .to_owned(),
        )),
    }
}

fn serve() -> Result<ExitCode> {
    for line in stdin().lines() {
        let reply = answer(&line?).unwrap_or_else(|reason| json!({"failed": reason}));
        writeln!(stdout(), "{reply}")?;
    }
    Ok(ExitCode::SUCCESS)
}

fn answer(line: &str) -> std::result::Result<Value, String> {
    let Question { run } = serde_json::from_str(line).map_err(|error| error.to_string())?;
    let turns = versus_rust::play(&run.scenario, run.mode, &run.url)?;
    Ok(json!({"turns": turns}))
}

fn versus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn judge() -> std::result::Result<Judge, String> {
    Judge::open(&versus())
}

/// Measures this framework, and Python with the word `python`.
fn compare_speed(words: &[&str]) -> std::result::Result<(), String> {
    let (mut programs, mut filter, mut grows) = (vec![speed::rust()?], "", false);
    for word in words {
        match *word {
            "growth" => grows = true,
            "python" => programs.insert(0, speed::python(&versus())?),
            other => filter = other,
        }
    }
    allow_many_files()?;
    let mut say = |name: &str| drop(writeln!(stderr(), "{name}"));
    let table = if grows {
        speed::growth_table(&programs, filter, &mut say)?
    } else {
        speed::table(&programs, filter, &mut say)?
    };
    write!(stdout(), "{table}").map_err(|error| error.to_string())
}

/// 200 conversations at once need more than the 256 open files that macOS allows. The programs under test get this limit too.
fn allow_many_files() -> std::result::Result<(), String> {
    let files = Resource::RLIMIT_NOFILE;
    let (now, most) = getrlimit(files).map_err(|error| error.to_string())?;
    setrlimit(files, now.max(most.min(4096)), most).map_err(|error| error.to_string())
}

fn work(url: &str) -> std::result::Result<(), String> {
    let plan = serde_json::from_reader(stdin()).map_err(|error| error.to_string())?;
    let used = to_value(speed::work(&plan, url)?).map_err(|error| error.to_string())?;
    writeln!(stdout(), "{used}").map_err(|error| error.to_string())
}

fn check(filter: &str) -> std::result::Result<(), String> {
    let verdict = judge()?.check(filter)?;
    let shown = writeln!(stdout(), "{}", verdict.table);
    shown.map_err(|error| error.to_string())?;
    if verdict.faults.is_empty() {
        return Ok(());
    }
    Err(verdict.faults.join("\n"))
}

fn report(end: std::result::Result<(), String>) -> Result<ExitCode> {
    let Err(reason) = end else {
        return Ok(ExitCode::SUCCESS);
    };
    writeln!(stderr(), "{reason}")?;
    Ok(ExitCode::FAILURE)
}
