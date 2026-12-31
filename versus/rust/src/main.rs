//! The runner as a program.
//!
//! Without words it reads one JSON object for each line on stdin and answers on stdout, as `versus/README.md` says. `check [FILTER]`
//! compares all scenarios with Python and shows the table. `accept [FILTER]` saves the differences of today as the accepted ones.
//! `speed [TURNS]` lets Python and this framework have the same long conversation, and shows the time and the memory.

use std::env::{args, current_exe};
use std::io::{Result, Write, stdin, stdout};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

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
        ["speed"] => report(compare_speed("200")),
        ["speed", turns] => report(compare_speed(turns)),
        // The process that `speed` measures.
        ["talk", mode, url] => report(talk(mode, url)),
        _ => report(Err(
            "usage: versus-rust [check [FILTER] | accept [FILTER] | speed [TURNS]]".to_owned(),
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

fn compare_speed(turns: &str) -> std::result::Result<(), String> {
    let turns = turns.parse().map_err(|_| "TURNS is a number".to_owned())?;
    let scenario = speed::long_conversation(turns);
    let own = current_exe().map_err(|error| error.to_string())?;
    let show = |cells: [String; 5]| {
        let shown = writeln!(stdout(), "| {} |", cells.join(" | "));
        shown.map_err(|error| error.to_string())
    };
    let titles = ["Framework", "Mode", "Seconds", "CPU seconds", "Peak MB"];
    show(titles.map(str::to_owned))?;
    show(["---", "---", "---:", "---:", "---:"].map(str::to_owned))?;
    for mode in [Mode::Whole, Mode::Stream] {
        for name in ["Python", "Rust"] {
            let mut program = if name == "Python" {
                speed::python(&versus())
            } else {
                let mut program = Command::new(&own);
                program.arg("talk");
                program
            };
            let used = speed::measure(&mut program, &scenario, mode)?;
            let number = |value: Option<f64>| {
                value.map_or_else(|| "unknown".to_owned(), |value| format!("{value:.2}"))
            };
            show([
                name.to_owned(),
                mode.name().to_owned(),
                number(Some(used.seconds)),
                number(used.cpu_seconds),
                number(used.peak_mb),
            ])?;
        }
    }
    Ok(())
}

fn talk(mode: &str, url: &str) -> std::result::Result<(), String> {
    let failed = |error: serde_json::Error| error.to_string();
    let mode: Mode = serde_json::from_value(mode.into()).map_err(failed)?;
    let scenario = serde_json::from_reader(stdin()).map_err(failed)?;
    let used = to_value(speed::talk(scenario, mode, url)?).map_err(failed)?;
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
    writeln!(std::io::stderr(), "{reason}")?;
    Ok(ExitCode::FAILURE)
}
