//! The runner as a program: one JSON object for each line, a question on stdin and its answer on stdout.

use std::io::{Result, Write, stdin, stdout};

use serde::Deserialize;
use serde_json::{Value, json};
use versus::{Mode, Scenario};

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

fn main() -> Result<()> {
    for line in stdin().lines() {
        let reply = answer(&line?).unwrap_or_else(|reason| json!({"failed": reason}));
        writeln!(stdout(), "{reply}")?;
    }
    Ok(())
}

fn answer(line: &str) -> std::result::Result<Value, String> {
    let Question { run } = serde_json::from_str(line).map_err(|error| error.to_string())?;
    let turns = versus_rust::play(&run.scenario, run.mode, &run.url)?;
    Ok(json!({"turns": turns}))
}
