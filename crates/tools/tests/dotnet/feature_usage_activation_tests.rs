//! `FeatureUsageActivationTests.cs` of the project for the shell tools

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_tools::shell::{LocalShellOptions, LocalShellTool, ShellExecutor, ShellMode};

#[tokio::test]
async fn run_async_marks_feature_usage_async() {
    let process = FreshProcess::start();
    let shell = LocalShellTool::new(LocalShellOptions {
        mode: ShellMode::Stateless,
        ..LocalShellOptions::default()
    })
    .unwrap();
    assert_eq!(process.token(), None);
    shell.run("echo feature-usage", None).await.unwrap();
    // The shell tools have the number 79 in the list of Python, and 69 in the one of .NET.
    assert_eq!(process.token().as_deref(), Some("v1.80000000000000000000"));
}
