//! The command `versus`. `README.md` explains it.

mod commands;

use std::env::args;
use std::process::ExitCode;

fn main() -> ExitCode {
    let words: Vec<String> = args().skip(1).collect();
    match commands::run(&words) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("versus: {error}");
            ExitCode::from(2)
        }
    }
}
