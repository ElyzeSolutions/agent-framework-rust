//! The command `versus-clients`. `README.md` explains it.

mod ask;
mod model;
mod people;
mod site;
mod tools;

use std::env::{args, current_exe};
use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use rmcp::ServiceExt as _;
use tokio::process::Command;

use crate::site::Site;

type Outcome<T> = Result<T, Box<dyn Error + Send + Sync>>;

const HELP: &str = "usage: versus-clients [run [arguments of pytest] | serve | mcp | ask <JSON>]";

#[tokio::main]
async fn main() -> ExitCode {
    let words: Vec<String> = args().skip(1).collect();
    match run(&words).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("versus-clients: {error}");
            ExitCode::from(2)
        }
    }
}

async fn run(words: &[String]) -> Outcome<bool> {
    let (command, rest) = words
        .split_first()
        .map_or(("run", words), |(first, rest)| (first.as_str(), rest));
    match command {
        "run" => play(rest).await,
        "serve" => {
            let mut site = Site::start().await?;
            eprintln!("{}", site.url);
            (&mut site.work).await?;
            Ok(true)
        }
        "mcp" => {
            let server = site::mcp()?;
            server
                .serve(rmcp::transport::stdio())
                .await?
                .waiting()
                .await?;
            Ok(true)
        }
        "ask" => ask::ask(rest.first().ok_or(HELP)?).await,
        _ => Err(HELP.into()),
    }
}

/// Starts the servers and lets Python play all tests against them.
async fn play(arguments: &[String]) -> Outcome<bool> {
    let site = Site::start().await?;
    let python = Path::new(env!("CARGO_MANIFEST_DIR")).join("python");
    // `-I`: Python loads nothing from the current folder and reads no variables for itself.
    let status = Command::new("uv")
        .args(["run", "--locked", "--directory"])
        .arg(python)
        .args(["python", "-I", "-m", "pytest"])
        .args(arguments)
        .env("VERSUS_URL", &site.url)
        .env("VERSUS_PROGRAM", current_exe()?)
        .kill_on_drop(true)
        .status()
        .await?;
    Ok(status.success())
}
