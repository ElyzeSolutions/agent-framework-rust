//! Where a command of the model runs.

use agent_framework_tools::shell::{
    LocalShellOptions, LocalShellTool, ShellApproval, ShellExecutor as _,
};
use tempfile::tempdir;

/// The documentation of the tool: each command starts in its directory.
#[tokio::test]
#[ignore = "T16: when the directory is gone, `cd` fails and the command runs where the last one was"]
async fn a_command_never_runs_outside_when_its_directory_is_gone() {
    let folder = tempdir().unwrap();
    let work = folder.path().join("work");
    let other = folder.path().join("other");
    std::fs::create_dir(&work).unwrap();
    std::fs::create_dir(&other).unwrap();
    let options = LocalShellOptions {
        workdir: Some(work.clone()),
        approval: ShellApproval::NotRequired,
        acknowledge_unsafe: true,
        ..LocalShellOptions::default()
    };
    let tool = LocalShellTool::new(options).unwrap();
    let result = tool.run("cd ../other", None).await.unwrap();
    assert_eq!(result.exit_code, 0);
    std::fs::remove_dir(&work).unwrap();
    // An error is right too.
    let result = tool.run("touch marker", None).await;
    assert!(!other.join("marker").exists(), "{result:?}");
}
