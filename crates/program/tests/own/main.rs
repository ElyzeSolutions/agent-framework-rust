//! The end of a real program with everything that it started.
#![cfg(test)]

use std::time::Duration;

use agent_framework_program::{ChildLauncher, Launcher as _, Program, ProgramCommand, variables};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(20);

/// A shell that starts another program. The other one writes a line, and then it waits for a minute.
fn nested() -> ProgramCommand {
    let (shell, arguments) = if cfg!(windows) {
        ("cmd.exe", ["/C", "ping -n 60 127.0.0.1"])
    } else {
        ("/bin/sh", ["-c", "(echo go; exec sleep 60); exit 0"])
    };
    let mut command = ProgramCommand::new(shell);
    command.arguments = arguments.map(str::to_owned).to_vec();
    command.environment = variables(|_| false);
    command
}

/// The output of the program after the other one has begun.
async fn begun() -> (
    BufReader<Box<dyn tokio::io::AsyncRead + Send + Unpin>>,
    Program,
) {
    let program = ChildLauncher.launch(nested()).await.unwrap();
    let Program {
        output,
        input,
        running,
    } = program;
    let mut output = BufReader::new(output);
    let mut line = String::new();
    while line.trim().is_empty() {
        let count = timeout(LIMIT, output.read_line(&mut line)).await;
        assert_ne!(count.unwrap().unwrap(), 0, "it ended too early");
    }
    let rest = Program {
        output: Box::new(tokio::io::empty()),
        input,
        running,
    };
    (output, rest)
}

/// The other program holds the output too. So the output ends only when both are gone.
async fn assert_all_ended(mut output: impl tokio::io::AsyncRead + Unpin) {
    let mut rest = Vec::new();
    let end = timeout(LIMIT, output.read_to_end(&mut rest)).await;
    end.expect("a program is left").unwrap();
}

#[tokio::test]
async fn a_kill_ends_what_the_program_started() {
    let (output, mut program) = begun().await;
    program.running.kill();
    assert_all_ended(output).await;
}

#[tokio::test]
async fn an_end_in_order_ends_what_the_program_started() {
    let (output, mut program) = begun().await;
    agent_framework_program::end(&mut *program.running).await;
    assert_all_ended(output).await;
}

#[tokio::test]
async fn a_drop_ends_what_the_program_started() {
    let (output, program) = begun().await;
    drop(program);
    assert_all_ended(output).await;
}
