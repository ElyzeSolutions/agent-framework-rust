//! The files of one run after another.

use std::path::Path;
use std::thread;
use std::time::Duration;

#[cfg(unix)]
use agent_framework_hyperlight::SandboxError;
use agent_framework_hyperlight::SandboxLimits;

use crate::common::{Fake, details, eventually, execute, provider, said};
#[cfg(unix)]
use crate::common::{raised, texts};
use crate::helpers::{Gate, files, usual, with_folder};

fn report() -> Vec<(&'static str, Vec<u8>)> {
    vec![("/output/report.txt", b"artifact".to_vec())]
}

/// Without this right, nobody can remove a file from the folder.
#[cfg(unix)]
fn forbid_changes(folder: &Path) {
    use std::os::unix::fs::PermissionsExt as _;

    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
}

/// Tools with an empty workspace.
fn tool(fake: &Fake, folder: &Path) -> agent_framework_core::Tool {
    let options = with_folder(folder, SandboxLimits::default());
    provider(&fake.sandboxes(), options).tool()
}

#[tokio::test]
async fn test_execute_code_tool_clears_output_after_rejection() {
    let folder = tempfile::tempdir().unwrap();
    let limits = SandboxLimits {
        max_output_file_bytes: 3,
        ..SandboxLimits::default()
    };
    let fake = usual();
    let sandboxes = fake.sandboxes();
    let tool = provider(&sandboxes, with_folder(folder.path(), limits)).tool();
    let contents = execute(&tool, "create-memory-output").await;
    assert!(
        details(&contents)
            .unwrap()
            .contains("per-file output limit")
    );
    let output = fake.setups()[0].output.clone().unwrap();
    eventually(|| !output.exists()).await;
}

#[cfg(unix)]
#[tokio::test]
async fn test_execute_code_tool_preserves_result_when_post_cleanup_fails() {
    let folder = tempfile::tempdir().unwrap();
    let fake = Fake::new(|stage, code| {
        if code == "fail" {
            return Ok(raised("boom"));
        }
        stage.write("report.txt", "artifact");
        forbid_changes(stage.output());
        Ok(said("done\n"))
    });
    let tool = tool(&fake, folder.path());
    let contents = execute(&tool, "create-output").await;
    // The model gets the whole result. The problem is only a reason for a new sandbox.
    assert_eq!(texts(&contents), ["done\n"]);
    assert_eq!(files(&contents), report());
    assert_eq!(contents.len(), 2);

    let next = execute(&tool, "fail").await;
    assert_eq!(files(&next).len(), 0);
    assert_eq!(details(&next), None);
    assert_eq!(fake.setups().len(), 2);
}

#[cfg(unix)]
#[tokio::test]
async fn test_cleanup_failed_entry_disposes_directories_without_blocking_result() {
    let folder = tempfile::tempdir().unwrap();
    let release = Gate::default();
    let gate = release.clone();
    let fake = Fake::new(|stage, _| {
        stage.write("report.txt", "artifact");
        forbid_changes(stage.output());
        Ok(said("done\n"))
    });
    let fake = fake.before(move |_, step| {
        if step == "drop" {
            gate.wait();
        }
        Ok(())
    });
    let tool = tool(&fake, folder.path());
    let contents = execute(&tool, "create-output").await;
    assert_eq!(files(&contents), report());
    let output = fake.setups()[0].output.clone().unwrap();
    assert!(output.exists());
    release.open();
    eventually(|| !output.exists()).await;
}

#[cfg(unix)]
#[tokio::test]
async fn test_execute_code_tool_preserves_exception_when_post_cleanup_fails() {
    for (detailed_errors, text) in [
        (false, "Code execution failed."),
        (true, "primary build failure"),
    ] {
        let folder = tempfile::tempdir().unwrap();
        let fake = Fake::new(|stage, _| {
            stage.write("report.txt", "artifact");
            forbid_changes(stage.output());
            Err(SandboxError::Failed("primary build failure".to_owned()))
        });
        let mut options = with_folder(folder.path(), SandboxLimits::default());
        options.detailed_errors = detailed_errors;
        let sandboxes = fake.sandboxes();
        let tool = provider(&sandboxes, options).tool();
        assert_eq!(details(&execute(&tool, "create-output").await), Some(text));
        eventually(|| sandboxes.ready() == 0).await;
    }
}

#[tokio::test]
async fn test_execute_code_tool_collects_output_files_without_backend_listing() {
    let folder = tempfile::tempdir().unwrap();
    let contents = execute(&tool(&usual(), folder.path()), "create-output").await;
    assert_eq!(files(&contents), report());
}

/// Writes its file only after the end of the run.
fn late() -> Fake {
    let fake = Fake::new(|stage, code| {
        if code == "create-delayed-output" {
            let path = stage.output().join("report.txt");
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(150));
                std::fs::write(path, "artifact").unwrap();
            });
        }
        Ok(said(""))
    });
    fake.with_late_files()
}

#[tokio::test]
async fn test_execute_code_tool_waits_for_unlisted_output_files_to_appear() {
    let folder = tempfile::tempdir().unwrap();
    let contents = execute(&tool(&late(), folder.path()), "create-delayed-output").await;
    assert_eq!(files(&contents), report());
}

#[tokio::test]
async fn test_execute_code_tool_waits_for_dynamically_addressed_output() {
    let folder = tempfile::tempdir().unwrap();
    let tool = tool(&late(), folder.path());
    let contents = execute(&tool, "create-delayed-output").await;
    assert_eq!(files(&contents), report());
    let next = execute(&tool, "None").await;
    assert_eq!(files(&next).len(), 0);
}

#[tokio::test]
async fn test_execute_code_tool_replaces_output_generation_after_empty_retry_window() {
    let folder = tempfile::tempdir().unwrap();
    let release = Gate::default();
    let gate = release.clone();
    let fake = late().before(move |stage, step| {
        if stage.number == 1 && step == "drop" {
            gate.wait();
        }
        Ok(())
    });
    let tool = tool(&fake, folder.path());
    assert_eq!(files(&execute(&tool, "None").await).len(), 0);
    // Now the file of the first run comes, but nobody looks there again.
    let output = fake.setups()[0].output.clone().unwrap();
    std::fs::write(output.join("late.txt"), "late-output").unwrap();
    assert_eq!(files(&execute(&tool, "None").await).len(), 0);
    assert_eq!(fake.setups().len(), 2);
    release.open();
}

#[tokio::test]
async fn test_output_dir_cleared_between_invocations() {
    let folder = tempfile::tempdir().unwrap();
    let fake = usual();
    let tool = tool(&fake, folder.path());
    assert_eq!(files(&execute(&tool, "create-output").await), report());
    assert_eq!(files(&execute(&tool, "ok").await).len(), 0);
    assert_eq!(fake.setups().len(), 1);
}
