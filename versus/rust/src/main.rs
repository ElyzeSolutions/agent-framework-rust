//! The runner as a program.
//!
//! Without words it reads one JSON object for each line on stdin and answers on stdout, as `versus/README.md` says. `check [FILTER]`
//! compares all scenarios with Python and shows the table. `accept [FILTER]` saves the differences of today as the accepted ones.

use std::env::args;
use std::io::{Result, Write, stdin, stdout};
use std::path::Path;
use std::process::ExitCode;

use serde::Deserialize;
use serde_json::{Value, json};
use versus::{Mode, Scenario};
use versus_rust::judge::Judge;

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
        _ => report(Err(
            "usage: versus-rust [check [FILTER] | accept [FILTER]]".to_owned()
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

fn judge() -> std::result::Result<Judge, String> {
    let versus = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    Judge::open(&versus)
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
    writeln!(std::io::stderr(), "{reason}")?;
    Ok(ExitCode::FAILURE)
}
