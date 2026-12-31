//! The commands are for a POSIX shell. The tests for PowerShell are in `powershell`.

mod approved;
mod capture;
mod close;
mod construct;
mod kill;
mod logs;
mod output;
mod posix;
mod powershell;
mod session;
mod stateless;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_tools::shell::{
    LocalShellOptions, LocalShellTool, SessionOptions, ShellApproval, ShellError, ShellExecutor,
    ShellMode, ShellResult, ShellSession,
};

use crate::host::strings;

const TIME: Option<Duration> = Some(Duration::from_secs(10));

fn persistent() -> LocalShellOptions {
    LocalShellOptions {
        approval: ShellApproval::NotRequired,
        acknowledge_unsafe: true,
        ..LocalShellOptions::default()
    }
}

fn stateless() -> LocalShellOptions {
    LocalShellOptions {
        mode: ShellMode::Stateless,
        ..persistent()
    }
}

fn tool(options: LocalShellOptions) -> Arc<LocalShellTool> {
    Arc::new(LocalShellTool::new(options).unwrap())
}

async fn run(tool: &LocalShellTool, command: &str) -> ShellResult {
    tool.run(command, None).await.unwrap()
}

fn session(shell: &[&str]) -> ShellSession {
    ShellSession::new(strings(shell), SessionOptions::default()).unwrap()
}

async fn ask(session: &ShellSession, command: &str) -> ShellResult {
    session.run(command, TIME).await.unwrap()
}

fn real(path: impl AsRef<Path>) -> String {
    let path = std::fs::canonicalize(path).unwrap();
    path.into_os_string().into_string().unwrap()
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

/// The shells of this computer.
fn shells(names: &[&'static str]) -> Vec<&'static str> {
    let mut shells = names.to_vec();
    shells.retain(|shell| Path::new(shell).exists());
    shells
}

fn session_error(result: Result<ShellResult, ShellError>) -> String {
    match result {
        Err(ShellError::Session(text)) => text,
        other => panic!("{other:?}"),
    }
}
