//! A real child process. It is a small script, never Claude Code.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use agent_framework_claude::{ClaudeAgent, ClaudeOptions};
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{AgentExt, Environment, StopToken};
use agent_framework_testkit::in_time;
use tempfile::TempDir;

/// Answers the first message, and has a function for the end of a turn.
const START: &str = r#"#!/bin/sh
read -r hello
printf '%s\n' '{"type":"control_response","response":{"subtype":"success","request_id":"req_1","response":{}}}'
say() { printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"%s"}}}\n' "$1"; }
done_() { printf '%s\n' '{"type":"result","is_error":false,"session_id":"s-1"}'; }
read -r prompt
"#;

/// An agent whose program is this script. It works in the folder.
fn agent(folder: &TempDir, script: &str, options: ClaudeOptions) -> ClaudeAgent {
    let file = folder.path().join("claude");
    std::fs::write(&file, format!("{START}{script}")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    let options = ClaudeOptions {
        cli_path: Some(file),
        cwd: Some(folder.path().into()),
        ..options
    };
    let builder = ClaudeAgent::builder().environment(Environment::empty());
    builder.options(options).build().unwrap()
}

/// Waits until the script wrote its number, and gives it.
async fn number(folder: &Path) -> String {
    in_time(async {
        loop {
            if let Ok(number) = std::fs::read_to_string(folder.join("number"))
                && number.ends_with('\n')
            {
                return number.trim().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
}

async fn is_gone(number: &str) {
    in_time(async {
        while Command::new("kill")
            .args(["-0", number])
            .output()
            .unwrap()
            .status
            .success()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn a_program_does_not_get_the_secrets_of_this_process() {
    // Cargo gives this variable to a test, and it stands for a secret here.
    assert!(std::env::var_os("CARGO_PKG_NAME").is_some());
    let script = r#"say "${CARGO_PKG_NAME:+secret},${PATH:+path},$OWN,$CLAUDECODE"; done_"#;
    for (inherit_environment, expected) in [(false, ",path,own,"), (true, "secret,path,own,")] {
        let folder = tempfile::tempdir().unwrap();
        let options = ClaudeOptions {
            env: [("OWN".to_owned(), "own".to_owned())].into(),
            inherit_environment,
            ..ClaudeOptions::default()
        };
        let answer = in_time(agent(&folder, script, options).run("Hi"))
            .await
            .unwrap();
        assert_eq!(answer.text(), expected);
    }
}

#[tokio::test]
async fn a_stop_ends_a_real_program_and_its_children() {
    let folder = tempfile::tempdir().unwrap();
    let script = "sleep 600 &\necho $! > number\nwait";
    let agent = agent(&folder, script, ClaudeOptions::default());
    let stop = StopToken::new();
    let run = tokio::spawn(agent.run("Hi").stop(&stop).into_future());
    let child = number(folder.path()).await;
    stop.stop("enough");
    assert_eq!(
        in_time(run).await.unwrap().unwrap_err().kind(),
        ErrorKind::Cancelled
    );
    is_gone(&child).await;
}

#[test]
fn a_program_that_ignores_the_end_does_not_outlive_the_runtime() {
    let folder = tempfile::tempdir().unwrap();
    let script = "trap '' TERM\necho $$ > number\nwhile :; do sleep 0.05; done";
    let agent = agent(&folder, script, ClaudeOptions::default());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let number = runtime.block_on(async {
        let run = tokio::spawn(agent.run("Hi").into_future());
        let number = number(folder.path()).await;
        run.abort();
        let _ = run.await;
        number
    });
    drop(runtime);
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(is_gone(&number));
}

#[tokio::test]
async fn a_program_that_writes_before_it_reads_does_not_block() {
    let folder = tempfile::tempdir().unwrap();
    // More than a pipe holds, before the script reads the prompt.
    let file = folder.path().join("claude");
    let script = START.replace(
        "read -r prompt\n",
        "i=0; while [ $i -lt 3000 ]; do say aaaaaaaaaaaaaaaaaaaa; i=$((i+1)); done\nread -r prompt\nsay \"${#prompt}\"; done_\n",
    );
    let agent = agent(&folder, "", ClaudeOptions::default());
    std::fs::write(&file, script).unwrap();
    let answer = in_time(agent.run("b".repeat(300_000))).await.unwrap();
    let text = answer.text();
    let length: usize = text.trim_start_matches('a').parse().unwrap();
    assert!(length > 300_000 && text.len() > 60_000);
}

#[tokio::test]
async fn a_program_that_does_not_start_says_why() {
    let folder = tempfile::tempdir().unwrap();
    let missing = ClaudeOptions {
        cli_path: Some(folder.path().join("nothing")),
        ..ClaudeOptions::default()
    };
    let nowhere = ClaudeOptions {
        cwd: Some(folder.path().join("nowhere")),
        ..missing.clone()
    };
    for (options, expected) in [
        (missing, "did not start"),
        (nowhere, "Working directory does not exist"),
    ] {
        let agent = ClaudeAgent::builder()
            .environment(Environment::empty())
            .options(options)
            .build()
            .unwrap();
        let error = in_time(agent.run("Hi")).await.unwrap_err();
        assert!(
            error
                .message()
                .starts_with("Failed to start Claude SDK client: "),
            "{error}"
        );
        assert!(error.message().contains(expected), "{error}");
    }
}
