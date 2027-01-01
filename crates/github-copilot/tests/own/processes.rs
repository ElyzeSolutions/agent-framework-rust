//! A real child process. It is a small script, never GitHub Copilot.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use agent_framework_core::{AgentExt, Environment};
use agent_framework_github_copilot::{GitHubCopilotAgent, ProgramOptions};
use agent_framework_testkit::in_time;
use tempfile::TempDir;

/// Answers each question with the same words. They are enough for a start.
const SERVE: &str = r#"
while read -r name length; do
  read -r empty
  length=$(printf %s "$length" | tr -d '\r')
  id=$(dd bs=1 count="$length" 2>/dev/null | sed 's/.*"id":\([0-9]*\).*/\1/')
  body="{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"ok\":true,\"protocolVersion\":4,\"version\":\"1.0.113\"}}"
  printf 'Content-Length: %s\r\n\r\n%s' "${#body}" "$body"
done
"#;

/// An agent whose program is this script. It works in the folder.
fn agent(folder: &TempDir, script: &str, options: ProgramOptions) -> GitHubCopilotAgent {
    let file = folder.path().join("copilot");
    // A child writes it. Linux starts no file that is open for writing, and a program that another test starts in the same moment would
    // inherit an open file of this process.
    let mut writer = Command::new("sh");
    writer.args([
        "-c",
        r#"printf '#!/bin/sh\n%s' "$1" > "$0" && chmod 755 "$0""#,
    ]);
    let status = writer.arg(&file).arg(script).status().unwrap();
    assert!(status.success());
    let options = ProgramOptions {
        cli_path: Some(file),
        folder: Some(folder.path().into()),
        ..options
    };
    let builder = GitHubCopilotAgent::builder().environment(Environment::empty());
    builder.program(options).build().unwrap()
}

/// Waits until the script wrote this file, and gives its line.
async fn line(folder: &Path, name: &str) -> String {
    in_time(async {
        loop {
            if let Ok(line) = std::fs::read_to_string(folder.join(name))
                && line.ends_with('\n')
            {
                return line.trim().to_owned();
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
    let script = r#"echo "${CARGO_PKG_NAME:+secret},${PATH:+path},$OWN" > seen"#;
    let script = format!("{script}\n{SERVE}");
    for (inherit_environment, expected) in [(false, ",path,own"), (true, "secret,path,own")] {
        let folder = tempfile::tempdir().unwrap();
        let options = ProgramOptions {
            env: [("OWN".to_owned(), "own".to_owned())].into(),
            inherit_environment,
            ..ProgramOptions::default()
        };
        let agent = agent(&folder, &script, options);
        in_time(agent.start()).await.unwrap();
        assert_eq!(line(folder.path(), "seen").await, expected);
        agent.stop().await;
    }
}

#[tokio::test]
async fn a_stop_ends_a_real_program_and_its_children() {
    let folder = tempfile::tempdir().unwrap();
    let script = format!("sleep 600 &\necho $! > child\necho $$ > number\n{SERVE}");
    let agent = agent(&folder, &script, ProgramOptions::default());
    in_time(agent.start()).await.unwrap();
    let numbers = [
        line(folder.path(), "child").await,
        line(folder.path(), "number").await,
    ];
    in_time(agent.stop()).await;
    for number in numbers {
        is_gone(&number).await;
    }
}

/// The program never answers. The run that waits for its start is dropped.
#[test]
fn a_program_that_ignores_the_end_does_not_outlive_the_runtime() {
    let folder = tempfile::tempdir().unwrap();
    let script = "trap '' TERM\necho $$ > number\nwhile :; do sleep 0.05; done";
    let agent = agent(&folder, script, ProgramOptions::default());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let number = runtime.block_on(async {
        let run = tokio::spawn(agent.run("Hi").into_future());
        let number = line(folder.path(), "number").await;
        run.abort();
        let _ = run.await;
        number
    });
    drop(runtime);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(is_gone(&number));
}

#[tokio::test]
async fn a_program_that_does_not_start_says_why() {
    let folder = tempfile::tempdir().unwrap();
    let options = ProgramOptions {
        cli_path: Some(folder.path().join("nothing")),
        ..ProgramOptions::default()
    };
    let builder = GitHubCopilotAgent::builder().environment(Environment::empty());
    let agent = builder.program(options).build().unwrap();
    let error = in_time(agent.run("Hi")).await.unwrap_err();
    let start = "Failed to start GitHub Copilot client: ";
    assert!(error.message().starts_with(start), "{error}");
}
