//! Compares the tests of this workspace with the tests of Microsoft.

mod catalog;
mod cli;
mod error;
mod files;
mod judge;
mod log_lines;
mod names;
mod news;
mod render;
mod report;
mod results;
mod rust_tests;
mod sources;
mod upstream;
mod wrappers;

use std::io::{self, Write};
use std::process::ExitCode;

use cli::{Arguments, Command, Format};
use error::Error;
use report::Report;
use results::Evidence;

fn main() -> ExitCode {
    let mut out = io::stdout().lock();
    match cli::parse(std::env::args().skip(1)).and_then(|arguments| run(&arguments, &mut out)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        // A closed pipe, as in `parity report | head`, is not a mistake.
        Err(Error::Output(error)) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr(), "error: {error}");
            ExitCode::from(2)
        }
    }
}

/// Returns `false` when the command worked and found something wrong.
fn run(arguments: &Arguments, out: &mut impl Write) -> Result<bool, Error> {
    let Arguments {
        command,
        root,
        clones,
    } = arguments;
    match command {
        Command::Help => out.write_all(cli::HELP.as_bytes())?,
        Command::Fetch => {
            sources::fetch(root, &sources::read(&root.join("parity"))?, clones)?;
            writeln!(out, "all sources have the revision in sources.toml")?;
        }
        Command::Catalog { check: true } => {
            return show_problems(&catalog::differences(root, clones)?, out);
        }
        Command::Catalog { check: false } => {
            for (file, tests) in catalog::write(root, clones)? {
                writeln!(out, "{tests:>6} {file}")?;
            }
        }
        Command::News => {
            let news = news::read(root)?;
            out.write_all(news.text.as_bytes())?;
            return Ok(!news.found);
        }
        Command::Check => {
            let mut problems = judge::judge(root)?.problems;
            problems.extend(log_lines::problems(root)?);
            problems.extend(wrappers::problems(root)?);
            return show_problems(&problems, out);
        }
        Command::Report {
            results,
            format,
            complete,
        } => {
            let judgement = judge::judge(root)?;
            let saved = root.join("parity/results");
            let names = |results| judgement.name_results(results);
            let evidence = Evidence::read(results.as_deref(), &saved, names)?;
            let report = Report::new(judgement, &evidence);
            let text = match format {
                Format::Table => render::table(&report),
                Format::List => render::open_tests(&report),
                Format::Markdown => render::markdown(&report),
                Format::Json => serde_json::to_string_pretty(&report)? + "\n",
            };
            out.write_all(text.as_bytes())?;
            let problems = report.problems.len();
            if problems > 0 {
                let message = "the numbers are not reliable, `parity check` shows the problems";
                writeln!(io::stderr(), "problems: {problems}, {message}")?;
            }
            let missing = report.missing();
            if *complete && missing > 0 {
                writeln!(io::stderr(), "not complete: {missing} tests are missing")?;
            }
            return Ok(!*complete || problems + missing == 0);
        }
    }
    Ok(true)
}

fn show_problems(problems: &[String], out: &mut impl Write) -> Result<bool, Error> {
    for problem in problems {
        writeln!(out, "{problem}")?;
    }
    match problems.len() {
        0 => writeln!(out, "no problems")?,
        count => writeln!(out, "problems: {count}")?,
    }
    Ok(problems.is_empty())
}
