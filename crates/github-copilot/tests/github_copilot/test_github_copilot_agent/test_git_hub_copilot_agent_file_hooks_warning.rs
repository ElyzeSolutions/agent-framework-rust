use std::path::Path;

use agent_framework_core::AgentExt;
use agent_framework_github_copilot::{CopilotOptions, GitHubCopilotAgent};
use agent_framework_testkit::{Logs, in_time};
use tempfile::TempDir;

use crate::common::FakeCopilot;

const WARNING: &str = "Not loading the file hooks";

/// Writes a hook that Copilot would run if hooks of the folder were on.
fn write_hook(folder: &Path) {
    let hooks = folder.join(".github").join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = r#"{"version": 1, "hooks": {"sessionStart": [{"type": "command", "command": "echo hello"}]}}"#;
    std::fs::write(hooks.join("sessionStart.json"), hook).unwrap();
}

fn with_hook() -> TempDir {
    let folder = tempfile::tempdir().unwrap();
    write_hook(folder.path());
    folder
}

fn options(folder: &Path, enable: Option<bool>) -> CopilotOptions {
    CopilotOptions {
        working_directory: Some(folder.into()),
        enable_file_hooks: enable,
        ..CopilotOptions::default()
    }
}

/// The warnings about hooks of two runs.
async fn warnings(agent: GitHubCopilotAgent) -> Vec<String> {
    let logs = Logs::start();
    for _ in 0..2 {
        in_time(agent.run("Hi")).await.unwrap();
    }
    let mut warnings = logs.warnings();
    warnings.retain(|text| text.contains(WARNING));
    warnings
}

async fn warnings_with(options: CopilotOptions) -> Vec<String> {
    let builder = FakeCopilot::usual().builder().options(options);
    warnings(builder.build().unwrap()).await
}

/// An agent on a client that the caller made in this folder.
fn on_client(folder: &Path, options: CopilotOptions) -> GitHubCopilotAgent {
    let client = FakeCopilot::usual().client(folder);
    let builder = GitHubCopilotAgent::builder()
        .client(client)
        .options(options);
    builder.build().unwrap()
}

#[tokio::test]
async fn test_warns_when_working_directory_defines_file_hooks() {
    let folder = with_hook();
    let warnings = warnings_with(options(folder.path(), None)).await;
    assert_eq!(warnings.len(), 1);
}

#[tokio::test]
async fn test_no_warning_without_file_hooks() {
    let folder = tempfile::tempdir().unwrap();
    assert_eq!(warnings_with(options(folder.path(), None)).await.len(), 0);
}

#[tokio::test]
async fn test_no_warning_when_caller_opted_in() {
    let folder = with_hook();
    let options = options(folder.path(), Some(true));
    assert_eq!(warnings_with(options).await.len(), 0);
}

#[tokio::test]
async fn test_no_warning_when_caller_opted_out() {
    let folder = with_hook();
    let options = options(folder.path(), Some(false));
    assert_eq!(warnings_with(options).await.len(), 0);
}

#[tokio::test]
async fn test_warning_is_emitted_once_per_agent() {
    let folder = with_hook();
    let options = options(folder.path(), None);
    for _ in 0..2 {
        // Another agent warns again.
        assert_eq!(warnings_with(options.clone()).await.len(), 1);
    }
}

#[tokio::test]
async fn test_uses_working_directory_configured_on_injected_client() {
    let folder = with_hook();
    let warnings = warnings(on_client(folder.path(), CopilotOptions::default())).await;
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains(folder.path().to_str().unwrap()));
}

#[tokio::test]
async fn test_session_working_directory_takes_precedence_over_client() {
    let (own, client) = (with_hook(), tempfile::tempdir().unwrap());
    let options = options(own.path(), None);
    let warnings = warnings(on_client(client.path(), options)).await;
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains(own.path().to_str().unwrap()));
}

/// A folder that is not there is no reason to stop.
#[tokio::test]
async fn test_unreadable_client_options_fall_back_to_process_directory() {
    let gone = tempfile::tempdir().unwrap().path().join("gone");
    let agent = on_client(&gone, CopilotOptions::default());
    assert_eq!(warnings(agent).await.len(), 0);
}
